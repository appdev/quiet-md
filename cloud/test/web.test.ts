import { expect, test } from "vitest";
import api from "../api/src/index";
import web from "../web/src/index";

test("the existing account addresses serve sign-in UI without a form or auth link", async () => {
  for (const path of ["/", "/?settings=sync", "/account", "/settings/account", "/login"]) {
    const response = web.fetch(new Request(`https://app.quiet.md${path}`));
    expect(response.status).toBe(200);
    const html = await response.text();
    for (const provider of ["Google", "Apple", "email"]) expect(html).toContain(`Sign in with ${provider}`);
    expect(html.match(/<button [^>]* disabled>/g)).toHaveLength(3);
    expect(html).not.toMatch(/<form|href="\/auth\/|<script/i);
  }
});

test("web auth and sync endpoints and the standalone sync API are gone", () => {
  for (const path of ["/auth/google", "/auth/apple", "/auth/email", "/v1/me", "/v1/libraries"]) {
    for (const method of ["GET", "POST"]) expect(web.fetch(new Request(`https://app.quiet.md${path}`, { method })).status).toBe(410);
  }
  expect(api.fetch().status).toBe(410);
});
