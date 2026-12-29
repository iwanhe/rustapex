-- Outgoing webhooks per application (E11-003, ADR-0028).
--
-- An administrator registers a URL and the workflow events it receives. The secret signs
-- each request (Standard Webhooks, HMAC-SHA256); it is returned once, when created or
-- rotated, and never shown again by the API.

create table webhooks (
   id              uuid           primary key,
   application_id  uuid           not null references applications (id) on delete cascade,
   url             varchar(2000)  not null,
   description     varchar(200),
   events          text[]         not null,
   secret          varchar(100)   not null,
   enabled         boolean        not null default true,
   created_by      varchar(200)   not null,
   created_at      timestamptz    not null default now(),
   updated_at      timestamptz    not null default now(),
   constraint webhooks_events_ck
      check (cardinality(events) > 0)
);

create index webhooks_application_ix on webhooks (application_id);

-- One row per event and webhook. The payload is fixed when the event fans out, so every
-- retry sends the same body under the same `webhook-id`.
create table webhook_deliveries (
   id               uuid           primary key,
   webhook_id       uuid           not null references webhooks (id) on delete cascade,
   event_type       varchar(40)    not null,
   event_key        varchar(100)   not null,
   payload          jsonb          not null,
   status           varchar(20)    not null default 'pending',
   attempts         integer        not null default 0,
   response_status  integer,
   last_error       text,
   created_at       timestamptz    not null default now(),
   updated_at       timestamptz    not null default now(),
   delivered_at     timestamptz,
   constraint webhook_deliveries_status_ck
      check (status in ('pending', 'delivered', 'failed', 'skipped')),
   constraint webhook_deliveries_event_uk
      unique (webhook_id, event_key)
);

create index webhook_deliveries_webhook_ix on webhook_deliveries (webhook_id, created_at desc);

-- Personal API tokens may carry the new `webhooks:manage` scope (ADMIN only).
alter table api_tokens
   drop constraint api_tokens_scopes_ck;

alter table api_tokens
   add constraint api_tokens_scopes_ck check (
      cardinality(scopes) > 0
      and scopes <@ array['apps:read', 'apps:write', 'roles:manage', 'webhooks:manage']::text[]
   );
