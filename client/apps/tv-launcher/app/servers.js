/*
 * Finding and remembering VOLT servers. Runs unbuilt on TV browsers back to
 * Chromium 68, so it keeps to ES5.
 */
window.VoltServers = (function () {
  'use strict';
  var PORT = '7070', STORE = 'volt.servers', REMEMBERED = 8;
  // The size of /player/volt-server.svg. Any page can show a server's pictures, but
  // only pages that the server trusts can read its answers, so a picture is the test.
  var MARK_WIDTH = 73, MARK_HEIGHT = 19;

  function numbers(host) {
    return /^\d{1,3}(\.\d{1,3}){3}$/.test(host) ? host.split('.').map(Number) : null;
  }

  function isThisDevice(host) {
    var ip = numbers(host);
    return host === 'localhost' || /\.localhost$/.test(host) || host === '[::1]' || host === '[::]' || Boolean(ip && (ip[0] === 127 || ip[0] === 0));
  }

  /* The rule every VOLT app follows: unencrypted connections stay on the home network. */
  function isHomeNetwork(host) {
    var ip = numbers(host);
    if (ip) {
      return ip[0] === 10 || (ip[0] === 172 && ip[1] >= 16 && ip[1] <= 31) || (ip[0] === 192 && ip[1] === 168) ||
        (ip[0] === 169 && ip[1] === 254) || (ip[0] === 100 && ip[1] >= 64 && ip[1] <= 127);
    }
    if (host.charAt(0) === '[') return /^\[(f[cd]|fe[89ab])/.test(host);
    return host.indexOf('.') < 0 || /\.(local|lan|home\.arpa|internal)$/.test(host);
  }

  /* The addresses that a typed address could mean, likeliest first. */
  function addresses(text) {
    var typed = text.trim(), scheme = /^([a-z][a-z0-9+.-]*):\/\//i.exec(typed), url;
    if (!typed) throw new Error('Type your server’s address first.');
    if (scheme && !/^https?$/i.test(scheme[1])) throw new Error('Start the address with http:// or https://.');
    try { url = new URL(scheme ? typed : 'http://' + typed); } catch (_) { throw new Error('That doesn’t look like an address. Try something like 192.168.1.10.'); }
    if (url.username || url.password) throw new Error('Leave the user name and password out of the address. You sign in next.');
    var host = url.hostname.toLowerCase().replace(/\.$/, ''), home = isHomeNetwork(host), secure = url.protocol === 'https:';
    if (isThisDevice(host)) throw new Error('That address means this TV. Use your server’s address on your network.');
    if (scheme && !secure && !home) throw new Error('A server outside your home needs an https:// address.');
    if (secure) return url.port ? ['https://' + host + ':' + url.port] : ['https://' + host, 'https://' + host + ':' + PORT];
    if (url.port) return (home ? ['http://' + host + ':' + url.port] : []).concat(scheme ? [] : ['https://' + host + ':' + url.port]);
    if (!home) return ['https://' + host, 'https://' + host + ':' + PORT];
    return ['http://' + host + ':' + PORT, 'http://' + host].concat(scheme ? [] : ['https://' + host]);
  }

  function remembered() {
    try {
      var saved = JSON.parse(localStorage.getItem(STORE));
      // Checked again on the way out, because an app update must not trust old data.
      return Array.isArray(saved) ? saved.filter(function (origin) {
        try { return addresses(origin).indexOf(origin) >= 0; } catch (_) { return false; }
      }) : [];
    } catch (_) { return []; }
  }

  function store(servers) {
    try { localStorage.setItem(STORE, JSON.stringify(servers.slice(0, REMEMBERED))); } catch (_) { /* The TV just asks again next time. */ }
  }

  function forget(origin) {
    store(remembered().filter(function (other) { return other !== origin; }));
  }

  /* Puts a server first, which makes it the one to open next time. */
  function remember(origin) {
    store([origin].concat(remembered().filter(function (other) { return other !== origin; })));
  }

  /* Asks whether a VOLT server is there. Returns a function that stops asking. */
  function check(origin, milliseconds, answer) {
    var image = new Image(), timer, done = false;
    function finish(found) {
      if (done) return;
      done = true;
      clearTimeout(timer);
      image.onload = image.onerror = null;
      if (!found) image.src = '';
      answer(found);
    }
    image.onload = function () { finish(image.naturalWidth === MARK_WIDTH && image.naturalHeight === MARK_HEIGHT); };
    image.onerror = function () { finish(false); };
    timer = setTimeout(function () { finish(false); }, milliseconds);
    image.src = origin + '/player/volt-server.svg?t=' + Date.now();
    return function () { answer = function () {}; finish(false); };
  }

  /* Answers with the first server that responds, or null when none does. */
  function first(origins, milliseconds, answer) {
    var waiting = origins.length, stops = [];
    function stop() { stops.forEach(function (one) { one(); }); }
    origins.forEach(function (origin) {
      stops.push(check(origin, milliseconds, function (found) {
        waiting--;
        if (found) { stop(); answer(origin); } else if (!waiting) answer(null);
      }));
    });
    return stop;
  }

  /* Every address beside this TV's own on a home network. */
  function neighbours(ip) {
    var parts = numbers(ip), found = [];
    if (!parts || !isHomeNetwork(ip)) return found;
    for (var last = 1; last < 255; last++) if (last !== parts[3]) found.push('http://' + parts.slice(0, 3).join('.') + '.' + last + ':' + PORT);
    return found;
  }

  function search(ip, found, done) {
    var queue = neighbours(ip), running = 0, stopped = false, stops = [];
    function next() {
      if (stopped) return;
      if (!queue.length) { if (!running) done(); return; }
      var origin = queue.shift();
      running++;
      stops.push(check(origin, 2000, function (yes) {
        running--;
        if (yes) found(origin);
        next();
      }));
    }
    if (!queue.length) { done(); return function () {}; }
    for (var lane = 0; lane < 40; lane++) next();
    return function () { stopped = true; stops.forEach(function (stop) { stop(); }); };
  }

  return {
    addresses: addresses, isHomeNetwork: isHomeNetwork, remembered: remembered, remember: remember, forget: forget,
    check: check, first: first, neighbours: neighbours, search: search
  };
}());
