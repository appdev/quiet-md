import { DurableObject } from "cloudflare:workers";

// Preserve the deployed class names and their stored data during the shutdown.
export class Account extends DurableObject { async alarm() {} }
export class Library extends DurableObject {
  webSocketMessage(socket: WebSocket) { socket.close(1001, "Quiet sync has retired"); }
}
export class Limiter extends DurableObject { async alarm() {} }

export default {
  fetch(): Response {
    return Response.json({ code: "retired", message: "Quiet sync has been retired." }, { status: 410, headers: { "Cache-Control": "no-store" } });
  },
};
