# Retired Quiet sync

The web Worker serves the account UI with disabled sign-in controls. The API Worker returns HTTP 410. The old Durable Object class names and migrations are retained for the data already stored on Cloudflare.

To inspect and test the account page locally from this directory, run `npm ci`, `npm test`, `npm run typecheck`, and `npm run dev:web`. The page is available on localhost port 8788.
