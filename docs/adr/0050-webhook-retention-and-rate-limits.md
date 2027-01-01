# ADR-0050: Webhook deliveries are kept for a retention period and sent within a rate limit

- Status: Accepted
- Date: 2027-01-01

## Context

ADR-0028 left two follow-ups for outgoing webhooks, carried forward from Phase 3 (E11-008, #166):
`webhook_deliveries` grows without end, and a burst of workflow events reaches a receiver as fast
as the workers can send it. A receiver that answers `429` under such a burst fails deliveries and
uses up their retries. Acceptance: deliveries older than the retention period are removed, and a
burst over the limit is delivered later, not dropped.

## Decision

1. **Retention is a server setting.** The daily platform job `webhook.prune` deletes finished
   deliveries (`delivered`, `skipped` or `failed`) whose last change is older than
   `RUSTAPEX_WEBHOOK_RETENTION_DAYS` (default 30, like `RUSTAPEX_JOBS_RETENTION_DAYS`).
   - Failed deliveries are deleted too, so the table does not grow with an endpoint that is down.
     The dead `webhook.deliver` job keeps its trail in the job queue (dead jobs are kept);
     queueing it again after its delivery was deleted sends nothing.
   - Pending deliveries, and any delivery whose job is still queued or running, are never
     deleted: a delivery that is being retried or waits for its slot is not lost.
   - It deletes in batches of 5,000 rows, so one run never holds a long transaction.
2. **The rate limit belongs to the webhook.** Like URLs and secrets (ADR-0028), it differs per
   receiver and environment, so it is administered with the webhook and not in metadata; the
   metadata schema does not change.
   - `rate_limit_per_minute` (1–600) is set on create or change through the API and
     `rustapex webhook create --rate-limit` / `rustapex webhook rate-limit`; `null` uses the
     server's `RUSTAPEX_WEBHOOK_RATE_LIMIT_PER_MINUTE` (default 60). Changes are audited.
   - The limiter is GCRA on the webhook row (`rate_tat`): a webhook of `n` per minute receives a
     burst of up to `n` requests at once, then one every `60/n` seconds. It is one atomic
     `update`, so it holds across replicas and workers without locks or a shared cache.
   - `ping` is not limited: an administrator tests an endpoint now.
3. **Over the limit, a delivery waits for its slot.** Before sending, `webhook.deliver` takes the
   webhook's next slot. If the slot is later, the delivery records `deferred_until` and the job
   is **deferred**: queued again for the slot without counting the attempt.
   - The job queue gains deferral: a handler may answer `Outcome::Deferred { until, reason }`
     instead of success or failure. The job goes back to `queued` at `until` (at most a day
     ahead), its attempt is given back, and the trail records `deferred`. `JobHandler::run`
     stays as it is; handlers that defer override `attempt`.
   - The slot is taken when the delivery is deferred, not again when it runs, so deliveries keep
     their order and none waits behind newer ones forever. A delivery that then fails takes a
     new slot for its retry.
   - Slots are compared with the database clock, like the job queue's `run_at`.

## Consequences

- A burst of `k` events to a webhook of `n` per minute takes about `(k - n) / n` minutes to
  drain; the backlog is visible as pending deliveries with `deferred_until` in
  `GET …/webhooks/{id}/deliveries` and `rustapex webhook deliveries`.
- Deferral does not use the 8 attempts of a delivery: a slow receiver under a limit still gets
  every event, and only real failures count.
- Lowering a webhook's limit affects new slots only; deliveries already waiting keep theirs.
- A receiver that needs more than 600 requests per minute from one webhook should be split
  across webhooks, or the limit raised in a later decision.
- The delivery history covers the retention period only; audits that need longer keep the
  receiver's own log.
