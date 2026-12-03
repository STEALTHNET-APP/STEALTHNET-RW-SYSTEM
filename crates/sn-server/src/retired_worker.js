self.addEventListener('install', () => {
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      const names = await caches.keys();
      await Promise.all(names.map((name) => caches.delete(name)));
      const pages = await self.clients.matchAll({ type: 'window' });
      await self.registration.unregister();
      await Promise.all(
        pages.map((page) => {
          const url = new URL(page.url);
          url.hash = '';
          return page.navigate(url.href).catch(() => null);
        }),
      );
    })(),
  );
});
