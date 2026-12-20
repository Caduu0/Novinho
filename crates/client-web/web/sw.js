// Service worker mínimo: guarda o "casco" do app para abrir rápido e mostrar uma tela offline.
// Nunca guarda a API, mensagens nem anexos.
const V = 'novinho-shell-v1';
self.addEventListener('install', (e) => { self.skipWaiting(); });
self.addEventListener('activate', (e) => {
  e.waitUntil(caches.keys().then((ks) => Promise.all(ks.filter((k) => k !== V).map((k) => caches.delete(k)))).then(() => self.clients.claim()));
});
self.addEventListener('fetch', (e) => {
  const r = e.request, u = new URL(r.url);
  if (r.method !== 'GET' || u.origin !== location.origin || !u.pathname.startsWith('/app/')) return;
  // rede primeiro (sempre a versão nova); se estiver sem internet, usa o que foi guardado
  e.respondWith(fetch(r).then((res) => {
    if (res.ok && (r.mode === 'navigate' || /\.(js|wasm|css|png|webmanifest)$/.test(u.pathname))) { const c = res.clone(); caches.open(V).then((ca) => ca.put(r.mode === 'navigate' ? '/app/' : r, c)); }
    return res;
  }).catch(() => caches.match(r.mode === 'navigate' ? '/app/' : r)));
});
