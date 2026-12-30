// Example notification plugin endpoint (E12-001, ADR-0039). No dependencies: Node 20 or later.
//
//   PLUGIN_SECRET=whsec_... node examples/plugins/notify/receiver.mjs
//
// RustAPEX POSTs `{ type: "plugin.action", timestamp, data }` to the endpoint it was installed
// with, signed like a Standard Webhooks request with the secret `rustapex plugin install`
// printed. This receiver checks the signature and the timestamp, refuses a repeated
// `webhook-id`, and prints the message it would send. Swap `deliver` for a call to a WhatsApp
// Business or email provider to make it real.
import { createHmac, timingSafeEqual } from "node:crypto";
import { createServer } from "node:http";

const secret = process.env.PLUGIN_SECRET ?? "";
const port = Number(process.env.PORT ?? 8090);
const TOLERANCE_SECONDS = 5 * 60;
const seen = new Set();

if (!secret.startsWith("whsec_")) {
  console.error("Set PLUGIN_SECRET to the secret `rustapex plugin install` printed.");
  process.exit(1);
}
const key = Buffer.from(secret.slice("whsec_".length), "base64");

/** Whether one of the space-separated `v1,<base64>` signatures matches `id.timestamp.body`. */
export function verify(id, timestamp, body, header) {
  const expected = createHmac("sha256", key).update(`${id}.${timestamp}.`).update(body).digest();
  return header.split(" ").some((sig) => {
    if (!sig.startsWith("v1,")) return false;
    const given = Buffer.from(sig.slice(3), "base64");
    return given.length === expected.length && timingSafeEqual(given, expected);
  });
}

function deliver({ action, inputs }) {
  switch (action) {
    case "send_whatsapp":
      console.log(`WhatsApp to ${inputs.to}: ${inputs.text}`);
      return true;
    case "send_email":
      console.log(`Email to ${inputs.to}${inputs.urgent ? " (urgent)" : ""}: ${inputs.subject}\n${inputs.body}`);
      return true;
    default:
      return false;
  }
}

createServer((req, res) => {
  const chunks = [];
  req.on("data", (c) => chunks.push(c));
  req.on("end", () => {
    const body = Buffer.concat(chunks);
    const id = req.headers["webhook-id"] ?? "";
    const timestamp = Number(req.headers["webhook-timestamp"] ?? 0);
    const signature = req.headers["webhook-signature"] ?? "";
    const age = Math.abs(Date.now() / 1000 - timestamp);
    if (req.method !== "POST" || !id || age > TOLERANCE_SECONDS || !verify(id, timestamp, body, signature)) {
      res.writeHead(401).end();
      return;
    }
    // Requests are sent at least once: the same `webhook-id` may come again after a retry.
    if (seen.has(id)) {
      res.writeHead(204).end();
      return;
    }
    const event = JSON.parse(body.toString("utf8"));
    if (event.type !== "plugin.action" || !deliver(event.data)) {
      res.writeHead(422).end();
      return;
    }
    seen.add(id);
    res.writeHead(202).end();
  });
}).listen(port, () => console.log(`example.notify listening on :${port}`));
