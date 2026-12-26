// beltcam offline cache.
//
// On install it stores the whole app: the page, and every script and wasm file the page
// references (their names change with each build, so they are read from the page itself).
// After that, requests are answered from the cache first and refreshed from the network in
// the background, so the app keeps working with no connection.
const CACHE = 'beltcam-v2';
const STATIC = ['./', './index.html', './manifest.json', './icon.svg'];

async function precache() {
  const cache = await caches.open(CACHE);
  const page = await fetch('./index.html', { cache: 'no-cache' });
  const html = await page.clone().text();
  await cache.put('./index.html', page);
  // Full URLs, so "./icon.svg" and "icon.svg" count once (addAll rejects duplicates).
  const abs = (u) => new URL(u, self.registration.scope).href;
  const assets = new Set(STATIC.map(abs));
  for (const m of html.matchAll(/(?:href|src|module_or_path:|from)\s*=?\s*['"]([^'"]+\.(?:js|wasm|css|json|svg|png))['"]/g)) {
    assets.add(abs(m[1]));
  }
  assets.delete(abs('./index.html'));
  await cache.addAll([...assets]);
}

self.addEventListener('install', (e) => {
  e.waitUntil(precache().then(() => self.skipWaiting()));
});

self.addEventListener('activate', (e) => {
  e.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (e) => {
  const url = new URL(e.request.url);
  if (e.request.method !== 'GET' || url.origin !== location.origin) return;
  e.respondWith(caches.open(CACHE).then(async (cache) => {
    // The page itself is looked up without its query string so `?foo` links still work.
    const key = e.request.mode === 'navigate' ? './index.html' : e.request;
    const cached = await cache.match(key, { ignoreSearch: e.request.mode === 'navigate' });
    const network = fetch(e.request).then((res) => {
      if (res.ok) cache.put(key, res.clone());
      return res;
    }).catch(() => cached || Response.error());
    return cached || network;
  }));
});
