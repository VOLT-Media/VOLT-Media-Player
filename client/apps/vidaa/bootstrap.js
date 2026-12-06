(function () {
  'use strict';
  var root = document.getElementById('root');
  var entry = document.currentScript.getAttribute('data-entry');
  function explain(message) {
    if (!root || root.childElementCount) return;
    root.style.cssText = 'max-width:900px;margin:100px auto;padding:40px;color:#f4f7fa;background:#212121;font:400 28px Inter,Arial,sans-serif;line-height:1.5';
    var heading = document.createElement('h1');
    heading.textContent = 'Volt could not open';
    heading.style.cssText = 'font-family:Unbounded,Inter,sans-serif;font-weight:800;letter-spacing:-.03em';
    var text = document.createElement('p');
    text.textContent = message;
    var retry = document.createElement('button');
    retry.textContent = 'Try again';
    retry.style.cssText = 'font:inherit;padding:20px 32px;background:#73cbc9;color:#071116;border:0;border-radius:8px';
    retry.onclick = function () { window.location.reload(); };
    root.appendChild(heading); root.appendChild(text); root.appendChild(retry);
    retry.focus();
  }
  if (!window.WebAssembly || typeof window.WebAssembly.instantiate !== 'function' || typeof window.WebAssembly.validate !== 'function' || !window.Promise || !window.fetch || !('noModule' in document.createElement('script'))) {
    explain('This TV browser does not support the features Volt needs. Check for a TV software update, then try again.');
    return;
  }
  // Probe the proposals required by the packaged Rust module with tiny valid
  // modules. This avoids fetching/compiling the full WASM client twice.
  var header = [0, 97, 115, 109, 1, 0, 0, 0];
  function body(instructions) {
    return header.concat([1, 4, 1, 96, 0, 0, 3, 2, 1, 0, 10, instructions.length + 3, 1, instructions.length + 1, 0], instructions);
  }
  var featureProbes = [
    header.concat([2, 8, 1, 1, 109, 1, 103, 3, 127, 1]), // mutable global import
    header.concat([4, 4, 1, 111, 0, 0]), // externref table
    header.concat([1, 6, 1, 96, 0, 2, 127, 127]), // multiple return values
    header.concat([11, 3, 1, 1, 0]), // passive data segment (bulk memory)
    body([65, 0, 192, 26, 11]), // i32.extend8_s
    body([67, 0, 0, 0, 0, 252, 0, 26, 11]) // i32.trunc_sat_f32_s
  ];
  for (var feature = 0; feature < featureProbes.length; feature++) {
    if (!window.WebAssembly.validate(new Uint8Array(featureProbes[feature]))) {
      explain('This TV browser has an older WebAssembly engine than Volt requires. Update the TV software, or use another supported Volt device.');
      return;
    }
  }
  var script = document.createElement('script');
  script.type = 'module'; script.src = entry;
  script.onerror = function () { explain('The player could not load. Check your connection to the Volt server and try again.'); };
  document.head.appendChild(script);
  window.setTimeout(function () { explain('The player is taking too long to start. Check your TV software and server connection, then try again.'); }, 45000);
}());
