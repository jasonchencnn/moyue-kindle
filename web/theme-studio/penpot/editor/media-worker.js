// Serve files only from this browser profile. The SVG exporter can request an embedded copy.
self.addEventListener('install', event => event.waitUntil(self.skipWaiting()));
self.addEventListener('activate', event => event.waitUntil(self.clients.claim()));
self.addEventListener('fetch', event => {
  const url = new URL(event.request.url);
  const match = /^\/assets\/by-file-media-id\/([0-9a-f-]{36})(?:\/thumbnail)?$/.exec(url.pathname);
  if (url.origin !== self.location.origin || !match) return;
  event.respondWith((async () => {
    const cache = await caches.open('moyue.penpot.media.v1');
    const result = await cache.match('/assets/by-file-media-id/' + match[1]);
    if (!result) return new Response(null, {status:404});
    if (url.searchParams.get('inline') !== '1') return result;
    const blob = await result.blob();
    const data = await new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(reader.result);
      reader.onerror = () => reject(reader.error);
      reader.readAsDataURL(blob);
    });
    return new Response(data, {headers:{'Content-Type':'text/plain'}});
  })());
});
