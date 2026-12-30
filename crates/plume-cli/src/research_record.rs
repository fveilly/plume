//! A loopback relay between Plume and a local endpoint that keeps every
//! exchange of a benchmark, so a failed or costly trial can be read
//! afterwards. It only ever carries the synthetic benchmark book.

use serde::Serialize;
use serde_json::Value;
use std::{
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

/// One request Plume sent and the reply as the endpoint wrote it.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Exchange {
    pub status: Option<u16>,
    pub request: Value,
    /// The reply body, streamed events included, without its headers.
    pub response: String,
}

pub(crate) struct Recorder {
    /// The origin Plume should send to instead of the endpoint.
    pub origin: String,
    exchanges: Arc<Mutex<Vec<Exchange>>>,
    /// Connections accepted and not yet kept.
    open: Arc<AtomicUsize>,
}

impl Recorder {
    /// Starts relaying to `upstream`, a loopback `http://host:port` origin. Without a server
    /// there, every trial would fail and the run would measure nothing.
    pub fn start(upstream: &str) -> io::Result<Self> {
        let address = upstream
            .strip_prefix("http://")
            .map(|rest| rest.trim_end_matches('/'))
            .filter(|address| !address.contains('/'))
            .ok_or_else(|| io::Error::other("recording needs an http://host:port endpoint"))?
            .to_owned();
        TcpStream::connect(&address).map_err(|error| {
            io::Error::other(format!(
                "no server answers at {upstream} ({error}); start it and run this again"
            ))
        })?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let origin = format!("http://{}", listener.local_addr()?);
        let exchanges = Arc::new(Mutex::new(Vec::new()));
        let open = Arc::new(AtomicUsize::new(0));
        let (kept, pending) = (Arc::clone(&exchanges), Arc::clone(&open));
        thread::spawn(move || {
            // Plume sends one request at a time.
            for client in listener.incoming().flatten() {
                pending.fetch_add(1, Ordering::SeqCst);
                if let Ok(exchange) = relay(client, &address) {
                    kept.lock().expect("exchanges").push(exchange);
                }
                pending.fetch_sub(1, Ordering::SeqCst);
            }
        });
        Ok(Self {
            origin,
            exchanges,
            open,
        })
    }

    /// The exchanges since the last call, once the relay has kept the
    /// last one: a reply can reach Plume before its connection closes.
    pub fn take(&self) -> Vec<Exchange> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.open.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        std::mem::take(&mut *self.exchanges.lock().expect("exchanges"))
    }
}

fn relay(mut client: TcpStream, address: &str) -> io::Result<Exchange> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        if client.read(&mut byte)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut lines = head.trim_end().split("\r\n");
    let request_line = lines.next().unwrap_or_default().to_owned();
    let mut length = 0;
    let mut forwarded = format!("{request_line}\r\nhost: {address}\r\nconnection: close\r\n");
    for line in lines {
        let name = line
            .split(':')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if name == "content-length" {
            length = line[name.len() + 1..].trim().parse().unwrap_or(0);
        }
        if name != "host" && name != "connection" {
            forwarded.push_str(line);
            forwarded.push_str("\r\n");
        }
    }
    forwarded.push_str("\r\n");
    let mut body = vec![0; length];
    client.read_exact(&mut body)?;
    let mut upstream = TcpStream::connect(address)?;
    upstream.write_all(forwarded.as_bytes())?;
    upstream.write_all(&body)?;
    let mut response = Vec::new();
    let mut buffer = [0; 16 * 1024];
    loop {
        let read = upstream.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        client.write_all(&buffer[..read])?;
        response.extend_from_slice(&buffer[..read]);
    }
    let _ = client.shutdown(std::net::Shutdown::Both);
    let text = String::from_utf8_lossy(&response);
    let (reply_head, reply_body) = text.split_once("\r\n\r\n").unwrap_or(("", &text));
    let chunked = reply_head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked");
    Ok(Exchange {
        status: reply_head
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok()),
        request: serde_json::from_slice(&body)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned())),
        response: if chunked {
            unchunk(reply_body)
        } else {
            reply_body.to_owned()
        },
    })
}

/// The body of a chunked reply without its chunk sizes.
fn unchunk(mut body: &str) -> String {
    let mut text = String::new();
    while let Some((size, rest)) = body.split_once("\r\n") {
        let Ok(size) = usize::from_str_radix(size.trim(), 16) else {
            break;
        };
        if size == 0 || rest.len() < size {
            text.push_str(rest.get(..size.min(rest.len())).unwrap_or(rest));
            break;
        }
        text.push_str(&rest[..size]);
        body = rest[size..].strip_prefix("\r\n").unwrap_or(&rest[size..]);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_refuses_an_endpoint_without_a_server() {
        // The system gives this port to nobody. One freed by the test could go to another test.
        let error = Recorder::start("http://127.0.0.1:1")
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("no server answers"), "{error}");
    }

    #[test]
    fn a_relayed_exchange_reaches_both_ends_and_is_kept() {
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", upstream.local_addr().unwrap());
        let server = thread::spawn(move || {
            // The first connection only checks that a server is there.
            drop(upstream.accept().unwrap());
            let (mut stream, _) = upstream.accept().unwrap();
            let mut received = Vec::new();
            let mut buffer = [0; 1024];
            while !String::from_utf8_lossy(&received).contains("{\"q\":1}") {
                let read = stream.read(&mut buffer).unwrap();
                received.extend_from_slice(&buffer[..read]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\ndata:\r\n3\r\n ok\r\n0\r\n\r\n")
                .unwrap();
            String::from_utf8_lossy(&received).into_owned()
        });
        let recorder = Recorder::start(&origin).unwrap();
        let mut client = TcpStream::connect(recorder.origin.trim_start_matches("http://")).unwrap();
        client
            .write_all(b"POST /v1/chat/completions HTTP/1.1\r\nHost: x\r\nConnection: keep-alive\r\ncontent-length: 7\r\n\r\n{\"q\":1}")
            .unwrap();
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert!(reply.ends_with("0\r\n\r\n"));
        let sent = server.join().unwrap().to_ascii_lowercase();
        assert!(sent.contains("connection: close") && !sent.contains("keep-alive"));
        let exchanges = recorder.take();
        assert_eq!(exchanges.len(), 1);
        assert_eq!(exchanges[0].status, Some(200));
        assert_eq!(exchanges[0].request["q"], 1);
        assert_eq!(exchanges[0].response, "data: ok");
        assert!(recorder.take().is_empty());
    }
}
