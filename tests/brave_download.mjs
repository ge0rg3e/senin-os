// Run from the checkout with Node 22+, Brave and a GBM-enabled Senin build.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import fs from 'node:fs';
import {setTimeout as wait} from 'node:timers/promises';
import {devTools} from './brave_cdp.mjs';

const root = fs.mkdtempSync('/tmp/senin-download-');
const env = {...process.env, XDG_RUNTIME_DIR: root, XDG_CONFIG_HOME: root,
  XDG_DATA_HOME: root, SENIN_FRAME_TRACE: '1',
  SENIN_RENDER_NODE: process.env.SENIN_RENDER_NODE || '/dev/dri/renderD128'};
for (const name of ['DISPLAY', 'WAYLAND_DISPLAY', 'WAYLAND_SOCKET', 'SENIN_DISPLAY']) delete env[name];
let server, browser, cdp, trace = '', log = '';
async function accelerated() {
  const {gpu} = await cdp.send('SystemInfo.getInfo', {}, null);
  for (const feature of ['gpu_compositing', 'webgl']) {
    assert.equal(gpu.featureStatus[feature], 'enabled', feature);
  }
  return gpu.auxAttributes.glRenderer;
}
async function stop(child) {
  if (!child?.pid || child.exitCode !== null || child.signalCode) return;
  child.kill();
  for (let i=0; i<30 && child.exitCode === null && !child.signalCode; i++) await wait(50);
  if (child.exitCode === null && !child.signalCode) child.kill('SIGKILL');
}
try {
  const compositor = process.argv[2] || 'target/release/senin-compositor';
  fs.accessSync(compositor, fs.constants.X_OK);
  fs.accessSync('/opt/brave.com/brave/brave', fs.constants.X_OK);
  server = spawn(compositor, ['--headless', '--dmabuf', '--desktop', 'distro/common/background.png'],
    {env, stdio: ['ignore', 'ignore', 'pipe']});
  server.stderr.on('data', b => { trace += b; });
  env.WAYLAND_DISPLAY = 'wayland-senin-' + server.pid;
  const socket = root + '/' + env.WAYLAND_DISPLAY;
  for (let i=0; i<100 && !fs.existsSync(socket); i++) await wait(50);
  assert.ok(fs.existsSync(socket), trace.slice(-800));

  // Exercise the real download popup. DevTools download overrides can hide it.
  fs.mkdirSync(root + '/Default');
  fs.writeFileSync(root + '/Default/Preferences', JSON.stringify({
    download: {default_directory: root, prompt_for_download: false}
  }));
  browser = spawn('/opt/brave.com/brave/brave', ['--user-data-dir=' + root,
    '--no-first-run', '--no-default-browser-check', '--ozone-platform=wayland',
    '--disable-sync', '--remote-debugging-pipe', '--enable-logging=stderr', 'about:blank'],
    {env, stdio: ['ignore', 'ignore', 'pipe', 'pipe', 'pipe']});
  browser.stderr.on('data', b => { log += b; });
  cdp = devTools(browser);
  await cdp.init();
  const renderer = await accelerated();
  const bytes = await cdp.ev(`(async () => {
    const canvas = document.createElement('canvas');
    const gl = canvas.getContext('webgl2', {preserveDrawingBuffer: true, failIfMajorPerformanceCaveat: true});
    if (!gl) throw Error('WebGL2 unavailable');
    canvas.width = 5760;
    canvas.height = 3240;
    gl.clearColor(.4, .6, .8, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    const jpeg = await new Promise(resolve => canvas.toBlob(resolve, 'image/jpeg', .92));
    const a = document.createElement('a');
    a.download = 'export.jpg';
    a.href = URL.createObjectURL(jpeg);
    document.body.appendChild(a);
    a.click();
    for (let i=0; i<40; i++) {
      await new Promise(resolve => setTimeout(resolve, 100));
      if (gl.isContextLost()) throw Error('WebGL context lost after download');
    }
    gl.clearColor(1, 0, 0, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    const pixel = new Uint8Array(4);
    gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
    if (pixel.join() !== '255,0,0,255') throw Error('Invalid pixel after download');
    return jpeg.size;
  })()`);
  assert.ok(bytes > 0);
  assert.equal(fs.statSync(root + '/export.jpg').size, bytes);
  assert.equal(await accelerated(), renderer);
  assert.doesNotMatch(log, /PrimeHandleToFD failed|GPU process exited unexpectedly/);
  assert.match(trace, /dma_frames=[1-9]/);
  console.log('PASS GPU compositing and WebGL after 5760x3240 JPEG download', renderer);
} finally {
  if (cdp && browser.exitCode === null) await cdp.send('Browser.close', {}, null).catch(() => {});
  await stop(browser);
  await stop(server);
  fs.rmSync(root, {recursive:true, force:true, maxRetries:5});
}
