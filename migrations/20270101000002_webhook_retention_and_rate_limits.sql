-- Webhook delivery retention and per-webhook rate limits (E11-008, #166, ADR-0050).
--
-- A webhook may override the server's default rate limit (requests per minute). `rate_tat`
-- is the limiter's state: the theoretical arrival time of the next request (GCRA). Every
-- delivery takes the next free slot; a delivery whose slot is later waits for it
-- (`deferred_until`) instead of being dropped.

alter table webhooks
   add column rate_limit_per_minute integer,
   add column rate_tat timestamptz;

alter table webhooks
   add constraint webhooks_rate_limit_ck
      check (rate_limit_per_minute between 1 and 600);

alter table webhook_deliveries
   add column deferred_until timestamptz;

-- The daily clean-up finds finished deliveries by their last change.
create index webhook_deliveries_finished_ix on webhook_deliveries (updated_at)
   where status <> 'pending';

-- A delivery job that waits for its slot is recorded as `deferred` in the job trail; the
-- wait does not count as an attempt.
alter table job_events
   drop constraint job_events_event_ck;

alter table job_events
   add constraint job_events_event_ck
      check (event in ('enqueued', 'started', 'succeeded', 'retry', 'expired', 'dead',
                       'requeued', 'deferred'));
