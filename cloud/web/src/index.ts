import { APPLE, EMAIL, GOOGLE, h, page } from "./html";
import { PRIVACY, TERMS } from "./legal";

const ACCOUNT_PATHS = new Set(["/", "/app", "/app/", "/app/index.html", "/account", "/account/", "/settings/account", "/settings/account/", "/sign-in", "/login"]);

function accountPage(): Response {
  return page({ title: "Quiet account", narrow: true }, `
    <h1>Quiet account</h1>
    <p class="lede">Account sign-in is unavailable.</p>
    <div class="card center">
      <p><button class="btn primary big disabled" disabled>${GOOGLE}Sign in with Google</button></p>
      <p><button class="btn apple big disabled" disabled>${APPLE}Sign in with Apple</button></p>
      <p><button class="btn big disabled" disabled>${EMAIL}Sign in with email</button></p>
    </div>`, { "Cache-Control": "no-store" });
}

export default {
  fetch(request: Request): Response {
    const path = new URL(request.url).pathname;
    if (path.startsWith("/v1/") || path.startsWith("/auth/") || request.method === "POST" && path.startsWith("/settings/account")) {
      return new Response("Quiet accounts and sync have been retired.", { status: 410, headers: { "Cache-Control": "no-store" } });
    }
    if (request.method !== "GET" && request.method !== "HEAD") return new Response(null, { status: 405, headers: { Allow: "GET, HEAD" } });
    if (ACCOUNT_PATHS.has(path)) return accountPage();
    // Release the old account app's cached shell while keeping its browser database and files.
    if (path === "/sw.js") return new Response(`
self.addEventListener('install', (event) => event.waitUntil(self.skipWaiting()));
self.addEventListener('activate', (event) => event.waitUntil((async () => {
  await Promise.all((await caches.keys()).filter((name) => name === 'quiet-shell' || name.startsWith('quiet-a-')).map((name) => caches.delete(name)));
  await self.registration.unregister();
  await self.clients.claim();
})()));
`, { headers: { "Content-Type": "text/javascript; charset=utf-8", "Cache-Control": "no-store" } });
    if (path === "/status") return page({ title: "Quiet status", narrow: true }, "<h1>Status</h1><p>Quiet sync has been retired.</p>");
    const policy = path === "/privacy" ? ["Privacy policy", PRIVACY] : path === "/terms" ? ["Terms of service", TERMS] : null;
    if (policy) return page({ title: `${policy[0]} · Quiet` }, `<h1>${h(policy[0])}</h1><p class="note">Archived policy for the retired Quiet sync service.</p><div class="prose">${policy[1]}</div>`);
    return page({ title: "Not found", narrow: true, status: 404 }, `<h1>Not found</h1><p><a href="/">Go to the start</a></p>`);
  },
};
