import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
const source = readFileSync(new URL('./bootstrap.js', import.meta.url), 'utf8');
function setup(supported) {
  const elements = [];
  const root = { childElementCount: 0, style: {}, appendChild(child) { elements.push(child); this.childElementCount++; } };
  const scripts = [];
  const document = {
    getElementById() { return root; }, currentScript: { getAttribute() { return '/player/assets/main.js'; } },
    createElement(tag) { return { tag, noModule: true, style: {}, focus() {} }; },
    head: { appendChild(script) { scripts.push(script); } },
  };
  const window = { Promise, fetch() {}, location: { reload() {} }, setTimeout() {} };
  if (supported) window.WebAssembly = supported === 'old-wasm' ? { instantiate() {}, validate() { return false; } } : WebAssembly;
  vm.runInNewContext(source, { window, document });
  return { elements, scripts };
}
test('unsupported TV receives an actionable message without running the player module', () => {
  const app = setup(false);
  assert.equal(app.scripts.length, 0);
  assert.match(app.elements[1].textContent, /TV software update/);
  assert.equal(app.elements[2].textContent, 'Try again');
});
test('supported TV loads shared player and explains entry download errors', () => {
  const app = setup(true);
  assert.equal(app.scripts[0].type, 'module');
  assert.equal(app.scripts[0].src, '/player/assets/main.js');
  app.scripts[0].onerror();
  assert.match(app.elements[1].textContent, /connection/);
});
test('old WASM proposals fail clearly before the shared player runs', () => {
  const app = setup('old-wasm');
  assert.equal(app.scripts.length, 0);
  assert.match(app.elements[1].textContent, /older WebAssembly engine/);
});
