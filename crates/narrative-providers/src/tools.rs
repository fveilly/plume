//! Read-only tools a model may call before it answers. Each connection
//! carries them in its own function-calling format: Chat Completions for a
//! local server, the Responses API for OpenAI and the ChatGPT plan.

use crate::EditorialRequest;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A tool the model may call: its name, purpose and JSON Schema parameters.
#[derive(Clone, Debug, Serialize)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

/// One call the model asked for, with its arguments as the JSON text it sent.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// The calls of one model turn and the result Plume returned for each, in
/// the same order.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ToolRound {
    pub calls: Vec<ToolCall>,
    pub results: Vec<String>,
}

/// A request with its tools and the rounds so far. Without `allow_calls`
/// the tools stay declared, so the history remains valid, but the model must
/// answer: a closing message after the rounds tells it so.
pub struct ToolExchange<'a> {
    pub request: &'a EditorialRequest,
    pub tools: &'a [ToolSpec],
    pub rounds: &'a [ToolRound],
    pub allow_calls: bool,
}

/// Sent after the last round when the research is over, and as the result
/// of any call the model asks for after it.
pub const RESEARCH_ENDED: &str = "Your research has ended: no more tool calls. Answer now in the required JSON format, from what you have already read. If what you read does not settle the question, say what it shows and what remains unknown.";

impl ToolExchange<'_> {
    /// The user messages: the manuscript, when supplied, and the task's
    /// message, the same JSON every connection sends without tools.
    pub(crate) fn messages(&self) -> Result<(Option<String>, String), serde_json::Error> {
        crate::cache::messages(self.request)
    }

    pub(crate) fn choice(&self) -> &'static str {
        if self.allow_calls { "auto" } else { "none" }
    }

    /// The message that ends the research, when calls are no longer allowed.
    pub(crate) fn closing(&self) -> Option<&'static str> {
        (!self.allow_calls).then_some(RESEARCH_ENDED)
    }

    /// Chat Completions messages that follow the system and user messages.
    pub(crate) fn chat_messages(&self) -> Vec<Value> {
        let mut messages = Vec::new();
        for round in self.rounds {
            messages.push(json!({
                "role": "assistant",
                "content": null,
                "tool_calls": round.calls.iter().map(|call| json!({
                    "id": call.id, "type": "function",
                    "function": {"name": call.name, "arguments": call.arguments},
                })).collect::<Vec<_>>(),
            }));
            for (call, result) in round.calls.iter().zip(&round.results) {
                messages.push(json!({"role": "tool", "tool_call_id": call.id, "content": result}));
            }
        }
        messages
    }

    pub(crate) fn chat_tools(&self) -> Vec<Value> {
        self.tools
            .iter()
            .map(|tool| {
                json!({"type": "function", "function": {
                    "name": tool.name, "description": tool.description, "parameters": tool.parameters,
                }})
            })
            .collect()
    }

    /// Responses API input items that follow the user message.
    pub(crate) fn response_items(&self) -> Vec<Value> {
        let mut items = Vec::new();
        for round in self.rounds {
            for call in &round.calls {
                items.push(json!({
                    "type": "function_call", "call_id": call.id,
                    "name": call.name, "arguments": call.arguments,
                }));
            }
            for (call, result) in round.calls.iter().zip(&round.results) {
                items.push(
                    json!({"type": "function_call_output", "call_id": call.id, "output": result}),
                );
            }
        }
        items
    }

    pub(crate) fn response_tools(&self) -> Vec<Value> {
        self.tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function", "name": tool.name, "description": tool.description,
                    "parameters": tool.parameters, "strict": false,
                })
            })
            .collect()
    }
}

/// Collects streamed Chat Completions tool-call fragments by their index.
#[derive(Default)]
pub(crate) struct CallFragments(Vec<ToolCall>);

impl CallFragments {
    pub(crate) fn add(
        &mut self,
        index: usize,
        id: Option<&str>,
        name: Option<&str>,
        arguments: Option<&str>,
    ) {
        // A server sends at most a few calls; a wild index is ignored.
        if index > 16 {
            return;
        }
        while self.0.len() <= index {
            self.0.push(ToolCall {
                id: String::new(),
                name: String::new(),
                arguments: String::new(),
            });
        }
        let call = &mut self.0[index];
        if let Some(id) = id.filter(|id| !id.is_empty()) {
            call.id = id.to_owned();
        }
        if let Some(name) = name {
            call.name.push_str(name);
        }
        if let Some(arguments) = arguments {
            call.arguments.push_str(arguments);
        }
    }

    /// The complete calls; a call without a name is dropped and a missing
    /// identifier is filled from its position.
    pub(crate) fn finish(self) -> Vec<ToolCall> {
        self.0
            .into_iter()
            .enumerate()
            .filter(|(_, call)| !call.name.is_empty())
            .map(|(index, mut call)| {
                if call.id.is_empty() {
                    call.id = format!("call_{index}");
                }
                call
            })
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{EvidenceRole, RequestEvidence};

    pub(crate) fn request() -> EditorialRequest {
        EditorialRequest {
            instruction: "Revise the selection.".into(),
            source_locale: "fr".into(),
            evidence: vec![RequestEvidence {
                role: EvidenceRole::Selection,
                text: "Le porteur traverse le quai.".into(),
            }],
        }
    }

    pub(crate) fn tools() -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "search_manuscript",
            description: "Search the book.",
            parameters: json!({"type": "object", "properties": {"query": {"type": "string"}}}),
        }]
    }

    pub(crate) fn rounds() -> Vec<ToolRound> {
        let call = |id: &str, query: &str| ToolCall {
            id: id.into(),
            name: "search_manuscript".into(),
            arguments: json!({ "query": query }).to_string(),
        };
        vec![
            ToolRound {
                calls: vec![call("a", "quai"), call("b", "porteur")],
                results: vec!["[1]".into(), "[2]".into()],
            },
            ToolRound {
                calls: vec![call("c", "train")],
                results: vec!["[3]".into()],
            },
        ]
    }

    #[test]
    fn each_round_lists_its_calls_before_their_results() {
        let (request, tools, rounds) = (request(), tools(), rounds());
        let exchange = ToolExchange {
            request: &request,
            tools: &tools,
            rounds: &rounds,
            allow_calls: true,
        };
        let chat = exchange.chat_messages();
        let roles = chat
            .iter()
            .map(|message| message["role"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(roles, ["assistant", "tool", "tool", "assistant", "tool"]);
        assert_eq!(chat[0]["tool_calls"][1]["id"], "b");
        assert_eq!(chat[2]["tool_call_id"], "b");
        let items = exchange.response_items();
        let kinds = items
            .iter()
            .map(|item| {
                format!(
                    "{}:{}",
                    item["type"].as_str().unwrap(),
                    item["call_id"].as_str().unwrap()
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            kinds,
            [
                "function_call:a",
                "function_call:b",
                "function_call_output:a",
                "function_call_output:b",
                "function_call:c",
                "function_call_output:c",
            ]
        );
        assert_eq!(exchange.choice(), "auto");
        assert_eq!(
            exchange.chat_tools()[0]["function"]["name"],
            "search_manuscript"
        );
        assert_eq!(exchange.response_tools()[0]["name"], "search_manuscript");
        // The user message is the same JSON as a request without tools.
        assert_eq!(
            exchange.messages().unwrap(),
            (
                None,
                r#"{"source_locale":"fr","evidence":[{"role":"selection","text":"Le porteur traverse le quai."}]}"#.to_owned()
            )
        );
    }

    #[test]
    fn streamed_fragments_join_by_index_and_unnamed_calls_are_dropped() {
        let mut fragments = CallFragments::default();
        fragments.add(0, Some("x"), Some("search_"), Some("{\"query\":"));
        fragments.add(0, None, Some("manuscript"), Some("\"quai\"}"));
        fragments.add(2, None, Some("read_scene"), Some("{}"));
        fragments.add(1, Some("lost"), None, Some("{}"));
        fragments.add(99, Some("wild"), Some("read_scene"), None);
        assert_eq!(
            fragments.finish(),
            [
                ToolCall {
                    id: "x".into(),
                    name: "search_manuscript".into(),
                    arguments: r#"{"query":"quai"}"#.into(),
                },
                ToolCall {
                    id: "call_2".into(),
                    name: "read_scene".into(),
                    arguments: "{}".into(),
                },
            ]
        );
    }
}
