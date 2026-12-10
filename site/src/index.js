// Static pages under public/, plus /api/stars, the repository's GitHub stars from
// here (cached an hour at the edge) so every reader gets them: the browser no longer asks GitHub,
// whose unauthenticated limit (60 an hour per address) left readers behind shared addresses on
// the number baked into the page.
const REPO = "https://api.github.com/repos/appdev/QingYu";
const SHIELDS = "https://img.shields.io/github/stars/appdev/QingYu.json";

export default {
  async fetch(req, env, ctx) {
    const url = new URL(req.url);
    if (url.pathname === "/api/stars") return stars(req, env, ctx);
    return env.ASSETS.fetch(req);
  },
};

async function stars(req, env, ctx) {
  const cache = caches.default;
  const key = new Request(new URL("/api/stars", req.url).toString());
  const hit = await cache.match(key);
  if (hit) return hit;
  const headers = { "user-agent": "quiet-md-site", accept: "application/vnd.github+json" };
  if (env.GITHUB_TOKEN) headers.authorization = `Bearer ${env.GITHUB_TOKEN.trim()}`;
  let n = null, text = null;
  try { const r = await fetch(REPO, { headers }); if (r.ok) n = (await r.json()).stargazers_count; } catch {}
  // Workers share their addresses, so GitHub's unauthenticated limit runs out there too (without
  // GITHUB_TOKEN): shields.io's badge, which asks GitHub with tokens of its own, says it rounded ("3.1k").
  if (typeof n !== "number") try { const r = await fetch(SHIELDS, { headers: { "user-agent": "quiet-md-site" } }); if (r.ok) text = (await r.json()).value; } catch {}
  if (typeof n !== "number" && typeof text !== "string") return new Response(JSON.stringify({ stars: null }), { status: 502, headers: { "content-type": "application/json", "cache-control": "no-store" } });
  const res = new Response(JSON.stringify(typeof n === "number" ? { stars: n } : { text }), { headers: { "content-type": "application/json", "cache-control": "public, max-age=3600" } });
  ctx.waitUntil(cache.put(key, res.clone()));
  return res;
}
