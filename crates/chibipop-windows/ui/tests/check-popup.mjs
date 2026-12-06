import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { copyFile, mkdir, mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { build, preview } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Navigate only the disposable settings host. The shipping app exposes no test command.
async function openFixture(profile, url, signal) {
  let port;
  while (!port) {
    signal.throwIfAborted();
    try {
      port = (await readFile(join(profile, 'EBWebView', 'DevToolsActivePort'), 'utf8')).split(/\r?\n/)[0];
    } catch (error) { if (error.code !== 'ENOENT') throw error; }
    if (!port) await delay(50);
  }
  let page;
  while (!page) {
    const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`, { signal })).json();
    page = targets.find(t => t.type === 'page' && t.url.includes('tauri.localhost'));
    if (!page) await delay(50);
  }
  const socket = new WebSocket(page.webSocketDebuggerUrl);
  try {
    await once(socket, 'open', { signal });
    socket.send(JSON.stringify({ id: 1, method: 'Page.navigate', params: { url } }));
    const [message] = await once(socket, 'message', { signal });
    const response = JSON.parse(message.data);
    assert(!response.error && !response.result?.errorText, JSON.stringify(response));
  } finally { socket.close(); }
}

const target = process.env.CARGO_TARGET_DIR || resolve('../../../target');
const scratch = await mkdtemp(join(tmpdir(), 'chibipop-popup-'));
const exe = join(scratch, 'chibipop.exe');
const profile = join(scratch, 'webview');
const report = Promise.withResolvers();
const config = { configFile: false, logLevel: 'error',
  // Give Tauri's mockIPC its own bridge. The host's real globals are read-only.
  define: {
    'window.__TAURI_INTERNALS__': 'window.__POPUP_TEST_IPC__',
    'window.__TAURI_EVENT_PLUGIN_INTERNALS__': 'window.__POPUP_TEST_EVENTS__',
  },
  plugins: [svelte(), {
  name: 'popup-test-result',
  configurePreviewServer(server) {
    server.middlewares.use('/result', async (req, res) => {
      if (req.method !== 'POST') { res.writeHead(405).end(); return; }
      let result = '';
      for await (const chunk of req) result += chunk;
      res.writeHead(204).end();
      report.resolve(result);
    });
  },
}], build: { target: 'esnext', outDir: join(scratch, 'dist'), rollupOptions: { input: 'tests/popup-placement.html' } },
preview: { host: '127.0.0.1', port: 0 } };
let server, host, closed;
try {
  await copyFile(join(target, 'release', 'chibipop.exe'), exe);
  const data = join(scratch, 'data');
  await mkdir(data);
  await build(config);
  server = await preview(config);
  const url = new URL('tests/popup-placement.html', server.resolvedUrls.local[0]);
  host = spawn(exe, ['settings-ui', '--mode', 'standalone', '--config', join(scratch, 'chibipop.toml'),
    '--dict', join(data, 'chibipop.sqlite')], { cwd: scratch, windowsHide: true, stdio: 'ignore',
    env: { ...process.env, LOCALAPPDATA: join(scratch, 'local'), APPDATA: join(scratch, 'roaming'),
      WEBVIEW2_USER_DATA_FOLDER: profile,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=0 --remote-debugging-address=127.0.0.1' } });
  closed = once(host, 'close');
  const signal = AbortSignal.timeout(45000);
  const result = await Promise.race([
    openFixture(profile, url.href, signal).then(() => report.promise),
    closed.then(([code]) => { throw new Error(`Settings closed before reporting the result (${code})`); }),
    once(signal, 'abort').then(() => { throw new Error('Timed out waiting for the WebView2 popup test'); }),
  ]);
  assert.equal(result, 'passed');
  console.log('WebView2 popup placement passed');
} finally {
  if (host) { host.kill(); await closed.catch(() => {}); }
  if (server) await server.close();
  await rm(scratch, { recursive: true, force: true, maxRetries: 8, retryDelay: 150 });
}
