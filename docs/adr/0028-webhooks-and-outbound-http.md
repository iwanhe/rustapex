# ADR-0028: Signed webhooks over a guarded outbound HTTP client

- Status: Accepted
- Date: 2026-12-29

## Context

E11-003 (#59) asks for outbound calls with SSRF protection and signed webhook payloads. It is
the first feature where the server sends requests to an address a user chose. Without a guard,
such a URL can reach the cloud metadata service (`169.254.169.254`), the database, the admin
interfaces of the internal network or the server itself. Workflow events are the first payload
worth sending; REST data sources will use the same client later.

## Decision

1. **One guarded client for every outbound request.** The new crate `rustapex-outbound` sends
   all requests to user-chosen addresses. It refuses:
   - schemes other than `https`, and URLs with a user name or password;
   - hosts outside `RUSTAPEX_OUTBOUND_ALLOWED_HOSTS`, when that allowlist is set (names,
     `*.example.com` patterns, IP addresses);
   - non-public addresses, whether written as literals (also in decimal, octal, hex or
     IPv4-mapped IPv6 form, which the URL parser normalises) or reached through DNS. Non-public
     means loopback, private, shared (CGNAT), link-local including `169.254.169.254`, unique
     local and link-local IPv6, NAT64 and 6to4 forms of those, multicast, documentation and
     reserved ranges.

   The name is resolved once. Every address must be public, and the connection is pinned to
   the addresses that were checked, so DNS rebinding cannot swap in an internal address. Redirects
   are never followed and environment proxies are ignored. Connect (5 s) and total timeouts
   (`RUSTAPEX_OUTBOUND_TIMEOUT_SECONDS`, default 10) always apply. Response bodies are read up to
   64 KiB and discarded; callers learn the status code only.
2. **Private hosts are an explicit, named exception.** `RUSTAPEX_OUTBOUND_PRIVATE_HOSTS` lists
   host names or addresses that may resolve to non-public addresses and may use plain `http`.
   It exists for development and tests (a receiver on the Docker network or `127.0.0.1`) and is
   empty in production. Listing an address does not list names that resolve to it.
3. **Webhooks are administered per application, not in metadata.** URLs differ per
   environment and secrets must not live in versioned metadata. `rustapex-webhooks` stores
   registrations (`webhooks`): URL, subscribed events, description, enabled flag and secret.
   - The admin API under `/api/v1/applications/{slug}/webhooks` and `rustapex webhook` manage
     them. Both need the new permission `webhooks:manage`, held by ADMIN only, because a
     webhook sends workflow facts outside the platform.
   - The URL is checked against the outbound policy when registered or changed, and again
     before every request.
   - At most 20 webhooks per application.
   - Creation, change, deletion and secret rotation are audited without the secret.
4. **Workflow events, fanned out through the job queue.** Subscribable events are
   `workflow.submitted`, `.approved`, `.rejected`, `.returned`, `.cancelled` and `.escalated`,
   one per trail action.
   - The engine enqueues `webhook.event` in the transaction that writes the trail event, only
     when an enabled webhook of the application subscribes to it.
   - That job writes one `webhook_deliveries` row per subscribed webhook, with the payload fixed
     at that moment, and enqueues one `webhook.deliver` per row (8 attempts, ADR-0026 backoff).
     Each endpoint therefore retries on its own, and a repeated fan-out adds nothing.
   - The payload carries application, workflow, instance, record key, status after the event,
     steps, actor, delegator and comment. It never carries the record's data.
   - `approved` on a step that hands over to another step reports `status: running`; the
     request is approved when `status` is `approved`.
5. **Standard Webhooks signatures.** Each request has `webhook-id` (the delivery id, stable
   across retries), `webhook-timestamp` (send time, Unix seconds) and `webhook-signature`:
   `v1,` + base64 HMAC-SHA256 of `id.timestamp.body` with the secret's 32 random bytes.
   - Secrets look like `whsec_…`. They are returned once, when created or rotated, and are
     never in listings, job payloads, logs or audit rows.
   - Rotation replaces the secret at once, retries included.
6. **Outcomes.** A 2xx response marks the delivery `delivered`. Any other status, a timeout or a
   connection failure marks it `failed` and fails the job, which retries. A destination the
   policy refuses is recorded and not retried. Disabled webhooks skip their pending deliveries.
   `POST …/ping` sends a `ping` event to test an endpoint, even while disabled.

## Consequences

- Receivers verify signatures with any Standard Webhooks library and should reject old
  timestamps and repeated `webhook-id` values.
- The server keeps webhook secrets in its database in a form it can use, as it must to sign.
  Database access therefore grants the ability to forge webhook calls; rotate after a leak.
- Deliveries are at least once: a crash between the receiver's answer and the bookkeeping
  repeats a request with the same `webhook-id`.
- Record-level events (create, update, delete), a Builder screen for webhooks, delivery
  retention and per-webhook rate limits are later work. REST data sources will reuse
  `rustapex-outbound`.
