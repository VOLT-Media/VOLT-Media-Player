(function () {
  'use strict';
  var input = document.getElementById('server');
  var button = document.querySelector('button');
  var message = document.getElementById('message');
  try { input.value = localStorage.getItem('volt.vidaa.server') || ''; } catch (_) { /* Storage is optional on TV. */ }
  document.getElementById('connect').addEventListener('submit', function (event) {
    event.preventDefault();
    try {
      var url = new URL(input.value.trim());
      if ((url.protocol !== 'https:' && url.protocol !== 'http:') || url.username || url.password) throw new Error('Use an http:// or https:// address without a username or password.');
      var hostname = url.hostname.toLowerCase().replace(/\.$/, '');
      if (/(^|\.)localhost$/.test(hostname) || /^127(?:\.\d{1,3}){3}$/.test(hostname) || hostname === '[::1]') {
        throw new Error('Use your server’s network address. Localhost refers to this TV.');
      }
      if (url.pathname !== '/' && url.pathname !== '/player' && url.pathname !== '/player/') throw new Error('Enter the server address without a page path, for example http://volt.example.com:7070.');
      try { localStorage.setItem('volt.vidaa.server', url.origin); } catch (_) { }
      window.location.assign(url.origin + '/player/');
    } catch (error) { message.textContent = error.message || 'Enter a valid Volt server address.'; input.focus(); }
  });
  document.addEventListener('keydown', function (event) {
    if (event.keyCode === 40 && document.activeElement === input) { event.preventDefault(); button.focus(); }
    else if (event.keyCode === 38 && document.activeElement === button) { event.preventDefault(); input.focus(); }
    else if (event.keyCode === 8 && document.activeElement !== input) { event.preventDefault(); input.focus(); }
  });
}());
