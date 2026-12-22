/*
 * The first screen of the TV apps: finds the viewer's server, then opens the player
 * that the server itself provides. Keeps to ES5, like servers.js.
 */
(function () {
  'use strict';
  var servers = window.VoltServers, platform = document.documentElement.getAttribute('data-platform');
  var OPENED = 'volt.opened', GIVE_UP_AFTER = 20000, SHOW_CONNECTING_FOR = 1500;
  // A page on https may not look at http pictures, so a hosted launcher cannot ask first.
  var canAsk = location.protocol !== 'https:';
  var TIZEN_KEYS = ['MediaPlayPause', 'MediaPlay', 'MediaPause', 'MediaStop', 'MediaRewind', 'MediaFastForward', 'ChannelUp', 'ChannelDown', 'Info'];
  var BACK = [27, 461, 10009], stop = function () {}, screen = null, found = [], beforeExit = null;

  function element(id) { return document.getElementById(id); }
  function readable(origin) { return origin.replace(/^http:\/\//, '').replace(/:7070$/, ''); }
  function setText(id, text) { element(id).textContent = text; element(id).hidden = !text; }

  function show(name) {
    screen = name;
    ['connecting', 'choose', 'address'].forEach(function (id) { element(id).hidden = id !== name; });
    window.scrollTo(0, 0);
  }

  function halt() { stop(); stop = function () {}; }

  /* The TV's own address, which tells where to look for servers. */
  function ownAddress(answer) {
    var settled = false;
    function settle(ip) { if (!settled) { settled = true; answer(ip || null); } }
    setTimeout(settle, 3000);
    try {
      if (platform === 'tizen') return settle(window.webapis.network.getIp());
      if (platform !== 'webos') return settle(null);
      var Bridge = window.WebOSServiceBridge || window.PalmServiceBridge, bridge = new Bridge();
      bridge.onservicecallback = function (text) {
        var status = {};
        try { status = JSON.parse(text); } catch (_) { /* Treated as not connected. */ }
        [status.wired, status.wifi].forEach(function (link) { if (link && link.state === 'connected') settle(link.ipAddress); });
        settle(null);
      };
      bridge.call('luna://com.palm.connectionmanager/getStatus', '{}');
    } catch (_) { settle(null); }
  }

  function open(origin) {
    servers.remember(origin);
    // Coming back to this page then means that the viewer wants to choose.
    try { sessionStorage.setItem(OPENED, 'true'); } catch (_) { /* It connects again instead. */ }
    location.href = origin + '/player/?tv-app=' + platform;
  }

  function connect(origins, failed) {
    halt();
    show('connecting');
    element('connecting-to').textContent = readable(origins[0]);
    if (document.activeElement) document.activeElement.blur();
    var started = Date.now(), timer = null, asking = function () {}, stopped = false;
    stop = function () { stopped = true; clearTimeout(timer); asking(); };
    function openSoon(origin) {
      timer = setTimeout(function () { stop = function () {}; open(origin); }, Math.max(0, SHOW_CONNECTING_FOR - (Date.now() - started)));
    }
    if (!canAsk) return openSoon(origins[0]);
    // A TV that has just been switched on can take a while to join the network.
    (function ask() {
      asking = servers.first(origins, 6000, function (origin) {
        if (stopped) return;
        if (origin) openSoon(origin);
        else if (Date.now() - started < GIVE_UP_AFTER) timer = setTimeout(ask, 1000);
        else { halt(); failed(); }
      });
    }());
  }

  function connectTo(origin) {
    connect([origin], function () {
      choose(readable(origin) + ' is not answering. Check that the server is switched on, and that this TV is on the same network.', origin);
    });
  }

  function button(text, className, action) {
    var made = document.createElement('button');
    made.type = 'button';
    made.className = className;
    made.textContent = text;
    made.addEventListener('click', action);
    return made;
  }

  function list(focused) {
    var saved = servers.remembered(), shown = element('servers'), target = null;
    var active = shown.contains(document.activeElement) ? document.activeElement.getAttribute('data-key') : null;
    shown.textContent = '';
    saved.concat(found.filter(function (origin) { return saved.indexOf(origin) < 0; })).forEach(function (origin) {
      var row = document.createElement('li'), isSaved = saved.indexOf(origin) >= 0, note = document.createElement('small');
      var server = button(readable(origin), 'server', function () { connectTo(origin); });
      server.setAttribute('data-key', origin);
      note.textContent = isSaved ? 'Used before' : 'Found on your network';
      server.appendChild(note);
      row.appendChild(server);
      if (isSaved) {
        var remove = button('Forget', 'forget', function () {
          servers.forget(origin);
          list();
          (shown.querySelector('.server') || element('search')).focus();
        });
        remove.setAttribute('data-key', 'forget ' + origin);
        remove.setAttribute('aria-label', 'Forget ' + readable(origin));
        row.appendChild(remove);
      }
      shown.appendChild(row);
      if (origin === focused) target = server;
    });
    if (active) [].forEach.call(shown.querySelectorAll('button'), function (one) { if (one.getAttribute('data-key') === active) one.focus(); });
    return target || shown.querySelector('.server');
  }

  function choose(problem, focused) {
    halt();
    show('choose');
    setText('problem', problem || '');
    setText('search-status', '');
    var target = list(focused);
    element('search').hidden = !canAsk || platform === 'vidaa';
    (target || (element('search').hidden ? element('type') : element('search'))).focus();
    if (!target && !element('search').hidden) search();
  }

  function search() {
    halt();
    var stopped = false, scan = function () {};
    stop = function () { stopped = true; scan(); setText('search-status', ''); };
    setText('search-status', 'Looking for VOLT servers on your network…');
    ownAddress(function (ip) {
      if (stopped) return;
      if (!ip || !servers.neighbours(ip).length) {
        setText('search-status', ip ? 'This network can’t be searched. Type your server’s address instead.' : 'This TV is not on a network, or doesn’t say which one. Check its network settings, or type your server’s address.');
        return;
      }
      scan = servers.search(ip, function (origin) {
        if (found.indexOf(origin) < 0) found.push(origin);
        var first = list();
        // Only take the focus from where the search itself left it.
        if (document.activeElement === element('search') && first) first.focus();
      }, function () {
        setText('search-status', found.length ? '' : 'No VOLT server answered. Check that it is switched on, or type its address.');
      });
    });
  }

  function typeAddress(problem) {
    halt();
    show('address');
    setText('address-problem', problem || '');
    element('address-input').focus();
  }

  function askToExit() {
    beforeExit = document.activeElement;
    element('exit').hidden = false;
    element('exit-yes').focus();
  }

  function stay() {
    element('exit').hidden = true;
    if (beforeExit) beforeExit.focus();
  }

  function exit() {
    if (window.tizen && window.tizen.application) window.tizen.application.getCurrentApplication().exit();
    else window.close();
  }

  function back() {
    if (!element('exit').hidden) stay();
    else if (screen === 'choose') askToExit();
    else choose();
  }

  /* Moves to the nearest button or field in the direction of the arrow. */
  function move(code) {
    var area = element('exit').hidden ? element(screen) : element('exit'), from = document.activeElement, best = null, least = Infinity;
    var choices = [].filter.call(area.querySelectorAll('button,input'), function (one) { return one !== from && one.offsetParent; });
    if (!area.contains(from)) { if (choices[0]) choices[0].focus(); return; }
    var a = from.getBoundingClientRect();
    choices.forEach(function (one) {
      var b = one.getBoundingClientRect(), vertical = code === 38 || code === 40;
      var ahead = code === 40 ? b.top - a.bottom : code === 38 ? a.top - b.bottom : code === 39 ? b.left - a.right : a.left - b.right;
      var aside = vertical ? Math.max(0, b.left - a.right, a.left - b.right) + Math.abs(b.left - a.left) / 10 : Math.max(0, b.top - a.bottom, a.top - b.bottom) * 100;
      if (ahead > -2 && ahead + aside < least) { least = ahead + aside; best = one; }
    });
    if (best) { best.focus(); best.scrollIntoView({ block: 'nearest' }); }
  }

  document.addEventListener('keydown', function (event) {
    var code = event.keyCode, typing = document.activeElement === element('address-input');
    if (BACK.indexOf(code) >= 0 || (code === 8 && !typing)) {
      event.preventDefault();
      if (!event.repeat) back();
    } else if (code >= 37 && code <= 40 && !(typing && (code === 37 || code === 39))) {
      event.preventDefault();
      move(code);
    } else if (typing && code === 65376) {
      // Done on Samsung's keyboard.
      document.activeElement.blur();
      element('address-form').querySelector('[type=submit]').focus();
    }
  });

  element('search').addEventListener('click', search);
  element('type').addEventListener('click', function () { typeAddress(); });
  element('address-cancel').addEventListener('click', function () { choose(); });
  element('exit-yes').addEventListener('click', exit);
  element('exit-no').addEventListener('click', stay);
  element('address-form').addEventListener('submit', function (event) {
    event.preventDefault();
    var typed = element('address-input').value, origins;
    try { origins = servers.addresses(typed); } catch (error) { typeAddress(error.message); return; }
    connect(origins, function () {
      typeAddress('No VOLT server answered at ' + typed.trim() + '. Check the address, and that the server is switched on and up to date.');
    });
  });

  // The player runs in the same window, so keys asked for here also reach it.
  TIZEN_KEYS.forEach(function (key) {
    try { window.tizen.tvinputdevice.registerKey(key); } catch (_) { /* Not a Samsung TV, or its remote has no such key. */ }
  });

  function start() {
    var saved = servers.remembered(), returning = false;
    try { returning = sessionStorage.getItem(OPENED) === 'true'; sessionStorage.removeItem(OPENED); } catch (_) { /* As if just opened. */ }
    if (saved.length && !returning) connectTo(saved[0]);
    else choose();
  }
  window.addEventListener('pageshow', function (event) { if (event.persisted) start(); });
  start();
}());
