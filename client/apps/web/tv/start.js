// Chooses the player build this TV can run, and explains when it can run neither.
// Written for any browser: it has to work where the player itself cannot.
(function () {
  'use strict';
  var root = document.getElementById('root');
  var builds = JSON.parse(document.getElementById('volt-builds').textContent);

  function explain(message) {
    if (!root || root.childNodes.length) return;
    root.style.cssText = 'max-width:900px;margin:100px auto;padding:40px;color:#f4f7fa;background:#16181f;border-radius:24px;font:400 28px Inter,Arial,sans-serif;line-height:1.5';
    var heading = document.createElement('h1');
    heading.textContent = 'VOLT could not open';
    var text = document.createElement('p');
    text.textContent = message;
    var retry = document.createElement('button');
    retry.textContent = 'Try again';
    retry.style.cssText = 'font:inherit;padding:20px 32px;background:#5fd3d0;color:#071116;border:0;border-radius:12px';
    retry.onclick = function () { window.location.reload(); };
    root.appendChild(heading); root.appendChild(text); root.appendChild(retry);
    retry.focus();
  }

  // Small modules that are valid only where each WebAssembly feature exists, so
  // nothing large is downloaded to find out.
  var header = [0, 97, 115, 109, 1, 0, 0, 0];
  function body(instructions) {
    return header.concat([1, 4, 1, 96, 0, 0, 3, 2, 1, 0, 10, instructions.length + 3, 1, instructions.length + 1, 0], instructions);
  }
  var modernModules = [
    header.concat([2, 8, 1, 1, 109, 1, 103, 3, 127, 1]), // imported mutable globals
    header.concat([4, 4, 1, 111, 0, 0]), // reference types
    header.concat([1, 6, 1, 96, 0, 2, 127, 127]), // several return values
    header.concat([11, 3, 1, 1, 0]), // bulk memory
    body([65, 0, 192, 26, 11]), // sign extension
    body([67, 0, 0, 0, 0, 252, 0, 26, 11]) // saturating conversions
  ];
  function runs(module) { return window.WebAssembly.validate(new Uint8Array(module)); }
  function supports() {
    try { return window.CSS.supports.apply(window.CSS, arguments); } catch (_) { return false; }
  }

  if (!window.WebAssembly || !window.WebAssembly.validate || !window.fetch || !window.AbortController ||
      !window.ResizeObserver || !('noModule' in document.createElement('script'))) {
    explain('This TV’s software is too old for VOLT. Check for a TV software update, or use VOLT on a phone, a computer or a streaming stick.');
    return;
  }
  var modern = supports('selector(:has(*))') && supports('height', '1dvh');
  for (var index = 0; modern && index < modernModules.length; index++) modern = runs(modernModules[index]);

  var build = modern ? builds.modern : builds.older;
  document.documentElement.setAttribute('data-volt-build', modern ? 'modern' : 'older');
  var failed = function () { explain('The player could not load. Check your connection to the VOLT server and try again.'); };
  var preload = document.createElement('link');
  preload.rel = 'modulepreload'; preload.href = build.entry;
  document.head.appendChild(preload);
  // The player measures its layout as it starts, so its styles have to be there first.
  var waiting = build.styles.length;
  function styled() {
    if (--waiting) return;
    var script = document.createElement('script');
    script.type = 'module'; script.src = build.entry; script.onerror = failed;
    document.head.appendChild(script);
  }
  build.styles.forEach(function (href) {
    var link = document.createElement('link');
    link.rel = 'stylesheet'; link.href = href; link.onload = styled; link.onerror = failed;
    document.head.appendChild(link);
  });
  window.setTimeout(function () {
    explain('The player is taking too long to start. Check your TV software and server connection, then try again.');
  }, 45000);
}());
