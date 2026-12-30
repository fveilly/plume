import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const codex = process.argv[2];
const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const plume = join(root, 'target', 'debug', process.platform === 'win32' ? 'plume.exe' : 'plume');
assert(codex && existsSync(codex), 'Supply the path to the installed Codex executable.');
assert(existsSync(plume), 'Build the plume-cli workspace package first.');

const scratch = mkdtempSync(join(root, 'target', 'codex-mcp-probe-'));
const clientHome = join(scratch, 'client');
const project = join(scratch, 'book');
mkdirSync(clientHome);
const fixture = join(scratch, 'synthetic.md');
const manuscript = '🪶 Maëlle entend le signal.\r\n\r\n***\r\n\r\nOTHER_SCENE_SECRET\r\n';
writeFileSync(fixture, manuscript);
const runPlume = args => execFileSync(plume, args, { encoding: 'utf8' });
runPlume(['init', project, '--source', 'fr-FR']);
runPlume(['--project', project, 'import', fixture]);
const manifest = JSON.parse(runPlume(['--project', project, 'inspect', '--json']));
const chapter = manifest.chapters[0];
const revision = chapter.revisions[0];
const scene = revision.scenes[0];
const grant = ['--project', project, 'mcp', 'serve', '--document', chapter.document_id,
  '--revision', revision.id, '--sha256', revision.sha256, '--scene', scene.id, '--budget', '8192'];

writeFileSync(join(clientHome, 'config.toml'), `model = "plume-offline-fixture"
model_provider = "plume_offline"
approval_policy = "never"
cli_auth_credentials_store = "ephemeral"
[model_providers.plume_offline]
name = "Plume offline probe"
base_url = "http://127.0.0.1:1/v1"
wire_api = "responses"
request_max_retries = 0
[analytics]
enabled = false
[mcp_servers.plume]
command = ${JSON.stringify(plume)}
args = ${JSON.stringify(grant)}
startup_timeout_sec = 10
`);

// Select a fresh Codex data directory for this subprocess and pass only OS necessities.
const env = { CODEX_HOME: clientHome };
for (const name of ['SystemRoot', 'WINDIR', 'PATH', 'Path', 'PATHEXT', 'TEMP', 'TMP', 'TMPDIR', 'USERPROFILE', 'LOCALAPPDATA', 'APPDATA', 'COMSPEC']) {
  if (process.env[name]) env[name] = process.env[name];
}
const executable = resolve(codex);
const processOptions = { env, cwd: project, windowsHide: true };
const version = execFileSync(executable, ['--version'], { ...processOptions, encoding: 'utf8' }).trim();
const client = spawn(executable, ['app-server', '--stdio'], { ...processOptions, stdio: ['pipe', 'pipe', 'pipe'] });
const stderr = [];
const pending = new Map();
let lastId = 0;
client.stderr.setEncoding('utf8');
client.stderr.on('data', chunk => stderr.push(chunk));
client.on('error', rejectPending);
client.stdin.on('error', rejectPending);
client.on('exit', code => rejectPending(new Error(`Codex App Server exited with ${code}`)));
const lines = createInterface({ input: client.stdout });
lines.on('line', line => {
  let message;
  try {
    message = JSON.parse(line);
  } catch (error) {
    rejectPending(error);
    return;
  }
  const request = pending.get(message.id);
  if (!request) return;
  pending.delete(message.id);
  clearTimeout(request.timer);
  if (message.error) request.reject(new Error(JSON.stringify(message.error)));
  else request.resolve(message.result);
});

function send(method, params) {
  return new Promise((resolve, reject) => {
    const id = ++lastId;
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new Error(`Codex App Server timed out at ${method}`));
    }, 14000);
    pending.set(id, { resolve, reject, timer });
    client.stdin.write(`${JSON.stringify({ method, id, params })}\n`);
  });
}

function rejectPending(error) {
  for (const { reject, timer } of pending.values()) {
    clearTimeout(timer);
    reject(error);
  }
  pending.clear();
}

try {
  await send('initialize', { clientInfo: { name: 'plume_mcp_probe', version: '1' }, capabilities: { experimentalApi: true } });
  client.stdin.write('{"method":"initialized"}\n');
  const inventory = await send('mcpServerStatus/list', { serverName: 'plume', detail: 'toolsAndAuthOnly' });
  const server = inventory.data.find(item => item.name === 'plume');
  assert(server, 'Codex did not discover the configured Plume server.');
  assert(!server.toolsError, server.toolsError);
  assert.deepEqual(Object.keys(server.tools).sort(), ['build_context', 'get_scene', 'search_manuscript']);

  // Start a local thread to address its MCP connection. Tool calls use no model turn.
  const thread = await send('thread/start', { cwd: project, ephemeral: true });
  const tool = (name, args) => send('mcpServer/tool/call', { threadId: thread.thread.id, server: 'plume', tool: name, arguments: args });
  const page = await tool('get_scene', {});
  const sceneBytes = Buffer.from(manuscript).subarray(scene.byte_range.start, scene.byte_range.end).toString('utf8');
  assert.equal(page.structuredContent.text, sceneBytes);
  assert.equal(page.structuredContent.scope.revision_sha256, revision.sha256);
  assert(!JSON.stringify(page).includes('OTHER_SCENE_SECRET'));
  const search = await tool('search_manuscript', { query: 'MAE\u{0308}LLE' });
  assert.equal(search.structuredContent.hits[0].text, 'Maëlle');
  const context = await tool('build_context', {});
  assert.equal(context.structuredContent.request.exact_scene, sceneBytes);
  assert(Buffer.byteLength(context.content[0].text) <= 8192);
  const denied = await tool('get_scene', { scene_id: revision.scenes[1].id });
  assert.equal(denied.isError, true);
  writeFileSync(join(project, 'manuscript', 'synthetic.md'), manuscript.replace('entend', 'écoute'));
  const stale = await tool('get_scene', {});
  assert.equal(stale.isError, true);

  console.log(JSON.stringify({ version, scratch, verified: [
    'tool discovery', 'exact scene', 'normalized search', 'bounded context', 'out-of-scope rejection', 'stale revision rejection',
  ] }));
} catch (error) {
  console.error(error.message);
  console.error(stderr.join('').slice(-7000));
  process.exitCode = 1;
} finally {
  client.stdin.end();
  lines.close();
  const timer = setTimeout(() => client.kill(), 1000);
  timer.unref();
}
