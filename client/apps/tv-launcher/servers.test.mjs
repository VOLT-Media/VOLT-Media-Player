import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const source = readFileSync(new URL("./app/servers.js", import.meta.url), "utf8");
/** `network` maps an address to the size of the picture it answers with. */
function load({ network = {}, storage = new Map() } = {}) {
  const asked = [];
  class Image {
    set src(address) {
      if (!address) return;
      const origin = new URL(address).origin, size = network[origin];
      asked.push(origin);
      setImmediate(() => {
        if (!size) return this.onerror?.();
        [this.naturalWidth, this.naturalHeight] = size;
        this.onload?.();
      });
    }
  }
  const localStorage = { getItem: key => storage.get(key) ?? null, setItem: (key, value) => storage.set(key, value) };
  const window = {};
  vm.runInNewContext(source, { window, URL, Image, localStorage, setTimeout, clearTimeout, Date });
  return { servers: window.VoltServers, asked, storage };
}
const plain = value => JSON.parse(JSON.stringify(value));
const mark = [73, 19];

test("tries the likeliest meaning of an address first", () => {
  const { servers } = load(), read = text => plain(servers.addresses(text));
  assert.deepEqual(read(" 192.168.1.10 "), ["http://192.168.1.10:7070", "http://192.168.1.10", "https://192.168.1.10"]);
  assert.deepEqual(read("nas:8080"), ["http://nas:8080", "https://nas:8080"]);
  assert.deepEqual(read("http://volt.local/player/?a=1#b"), ["http://volt.local:7070", "http://volt.local"]);
  assert.deepEqual(read("volt.example.com"), ["https://volt.example.com", "https://volt.example.com:7070"]);
  assert.deepEqual(read("https://volt.example.com:8443"), ["https://volt.example.com:8443"]);
});

test("keeps unencrypted connections on the home network", () => {
  const { servers } = load();
  for (const host of ["10.0.0.4", "172.16.0.1", "172.31.9.9", "192.168.0.2", "169.254.1.1", "100.64.0.1", "[fd00::1]", "[fe80::1]", "nas", "volt.local", "volt.lan", "volt.home.arpa", "volt.internal"]) {
    assert.ok(servers.isHomeNetwork(host), host);
  }
  for (const host of ["8.8.8.8", "172.32.0.1", "100.128.0.1", "[2001:db8::1]", "example.com", "volt.local.example.com"]) {
    assert.ok(!servers.isHomeNetwork(host), host);
    assert.throws(() => servers.addresses(`http://${host}`), /https/, host);
    assert.ok(plain(servers.addresses(host)).every(origin => origin.startsWith("https:")), host);
  }
});

test("refuses scripts, passwords and addresses that mean the TV itself", () => {
  const { servers } = load();
  for (const text of ["", "javascript:alert(1)", "file:///etc/hosts", "ftp://nas", "http://me:secret@192.168.1.10", "me:secret@nas", "localhost", "http://volt.localhost:7070", "127.0.0.1", "http://127.1", "[::1]", "0.0.0.0", "a b"]) {
    assert.throws(() => servers.addresses(text), undefined, text);
  }
});

test("accepts only an answer that is VOLT's own picture", async () => {
  const { servers } = load({ network: { "http://10.0.0.2:7070": mark, "http://10.0.0.3:7070": [16, 16] } });
  const check = origin => new Promise(resolve => servers.check(origin, 100, resolve));
  assert.equal(await check("http://10.0.0.2:7070"), true);
  assert.equal(await check("http://10.0.0.3:7070"), false);
  assert.equal(await check("http://10.0.0.4:7070"), false);
});

test("connects to whichever address answers", async () => {
  const { servers } = load({ network: { "http://nas": mark } });
  assert.equal(await new Promise(resolve => servers.first(servers.addresses("nas"), 100, resolve)), "http://nas");
  assert.equal(await new Promise(resolve => servers.first(["http://other"], 100, resolve)), null);
});

test("searches the TV's own network and nothing else", async () => {
  const { servers, asked } = load({ network: { "http://192.168.1.10:7070": mark } }), found = [];
  await new Promise(resolve => servers.search("192.168.1.50", origin => found.push(origin), resolve));
  assert.deepEqual(found, ["http://192.168.1.10:7070"]);
  assert.equal(asked.length, 253);
  assert.ok(asked.every(origin => origin.startsWith("http://192.168.1.")));
  assert.equal(servers.neighbours("8.8.8.8").length, 0);
});

test("remembers servers with the latest first, and drops damaged entries", () => {
  const { servers, storage } = load();
  servers.remember("http://10.0.0.2:7070");
  servers.remember("https://volt.example.com");
  servers.remember("http://10.0.0.2:7070");
  assert.deepEqual(plain(servers.remembered()), ["http://10.0.0.2:7070", "https://volt.example.com"]);
  servers.forget("http://10.0.0.2:7070");
  assert.deepEqual(plain(servers.remembered()), ["https://volt.example.com"]);
  storage.set("volt.servers", '["javascript:alert(1)","http://example.com",7,"http://10.0.0.9:7070"]');
  assert.deepEqual(plain(servers.remembered()), ["http://10.0.0.9:7070"]);
  storage.set("volt.servers", "{broken");
  assert.deepEqual(plain(servers.remembered()), []);
});
