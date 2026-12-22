// Shows alerts from the VOLT server while the player is closed. It does nothing else:
// pages are never cached here.
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", event => event.waitUntil(self.clients.claim()));

self.addEventListener("push", event => {
  let alert = {};
  try { alert = event.data?.json() ?? {}; } catch { /* Shown as a general alert below. */ }
  event.waitUntil(self.registration.showNotification(alert.title || "VOLT", {
    body: alert.body || "",
    // A newer alert about the same thing takes the place of the old one.
    tag: alert.group || "volt",
    renotify: true,
    icon: "/player/notification-icon.png",
    data: { link: alert.link || "/player/notifications" },
  }));
});

self.addEventListener("notificationclick", event => {
  event.notification.close();
  const link = new URL(event.notification.data?.link || "/player/notifications", self.location.origin);
  if (link.origin !== self.location.origin) return;
  event.waitUntil((async () => {
    const pages = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
    // An open player is reused unless something is playing in it.
    const page = link.pathname.startsWith("/player/") && pages.find(candidate => {
      const path = new URL(candidate.url).pathname;
      return path.startsWith("/player/") && !path.startsWith("/player/watch/");
    });
    if (!page) return self.clients.openWindow(link.href);
    await page.focus();
    page.postMessage({ type: "volt-open", path: link.pathname + link.search });
  })());
});
