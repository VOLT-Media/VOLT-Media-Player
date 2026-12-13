import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
const source = readFileSync(new URL('./launcher/launcher.js', import.meta.url), 'utf8');
function setup(value) {
  const handlers = {}; const state = { value, destination: null, focus: null };
  const input = { value, focus() { state.focus = input; document.activeElement = input; } };
  const button = { focus() { state.focus = button; document.activeElement = button; } };
  const message = { textContent: '' };
  const form = { addEventListener(name, fn) { handlers[name] = fn; } };
  const document = { activeElement: input, getElementById(id) { return { server: input, message, connect: form }[id]; }, querySelector() { return button; }, addEventListener(name, fn) { handlers[name] = fn; } };
  vm.runInNewContext(source, { document, URL, localStorage: { getItem() { return value; }, setItem() {} }, window: { location: { assign(url) { state.destination = url; } } } });
  return { input, button, message, state, submit() { handlers.submit({ preventDefault() {} }); }, key(keyCode) { handlers.keydown({ keyCode, preventDefault() {} }); } };
}
test('connects to the server player and strips URL queries/fragments', () => {
  const app = setup('http://192.168.1.10:7070/player/?ignored=1#ignored'); app.submit();
  assert.equal(app.state.destination, 'http://192.168.1.10:7070/player/');
});
test('rejects executable schemes, credentials, TV loopback and unintended page paths', () => {
  for (const url of ['javascript:alert(1)', 'file:///tmp/index.html', 'http://admin:password@192.168.1.10:7070', 'http://localhost:7070', 'http://localhost.:7070', 'http://volt.localhost:7070', 'http://127.0.0.1:7070', 'http://127.128.0.7:7070', 'http://127.1:7070', 'http://[::1]:7070', 'http://192.168.1.10/admin']) {
    const app = setup(url); app.submit(); assert.equal(app.state.destination, null, url); assert.notEqual(app.message.textContent, '', url);
  }
});
test('connects to network addresses resembling loopback', () => {
  for (const address of ['localhost-media.home', '127.volt.example', '[::10]']) {
    const app = setup(`http://${address}:7070`);
    app.submit();
    assert.equal(app.state.destination, `http://${address}:7070/player/`);
  }
});
test('remote arrows and Back retain usable focus', () => {
  const app = setup(''); app.key(40); assert.equal(app.state.focus, app.button);
  app.key(38); assert.equal(app.state.focus, app.input);
  app.key(40); app.key(8); assert.equal(app.state.focus, app.input);
});
