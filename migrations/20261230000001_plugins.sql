-- Action plugins over HTTP (E12-001, ADR-0039).
--
-- An administrator installs a plugin from its manifest: the endpoint the server calls, the
-- permissions the manifest declares and the ones granted. The secret signs each request
-- (Standard Webhooks, HMAC-SHA256); it is returned once, when installed or rotated.

create table plugins (
   id                  varchar(100)   primary key,
   name                varchar(100)   not null,
   version             varchar(64)    not null,
   manifest            jsonb          not null,
   endpoint            varchar(2000)  not null,
   granted             text[]         not null,
   secret              varchar(100)   not null,
   enabled             boolean        not null default true,
   installed_by        varchar(200)   not null,
   created_at          timestamptz    not null default now(),
   updated_at          timestamptz    not null default now(),
   constraint plugins_granted_ck
      check (granted <@ array['outbound_http', 'item_values', 'user_identity']::text[])
);

-- One row per plugin step that ran on a submit. The payload is fixed when the step runs, so
-- every retry sends the same body under the same `webhook-id`. Rows outlive an uninstalled
-- plugin, as a record of what was sent.
create table plugin_invocations (
   id               uuid           primary key,
   plugin_id        varchar(100)   not null,
   action           varchar(63)    not null,
   application_id   uuid           references applications (id) on delete cascade,
   page_id          varchar(63)    not null,
   payload          jsonb          not null,
   status           varchar(20)    not null default 'pending',
   attempts         integer        not null default 0,
   response_status  integer,
   last_error       text,
   created_by       varchar(200)   not null,
   created_at       timestamptz    not null default now(),
   updated_at       timestamptz    not null default now(),
   delivered_at     timestamptz,
   constraint plugin_invocations_status_ck
      check (status in ('pending', 'delivered', 'failed', 'refused', 'skipped'))
);

create index plugin_invocations_plugin_ix on plugin_invocations (plugin_id, created_at desc);

-- Managing plugins is its own permission: `plugins:manage` (ADMIN).
alter table api_tokens
   drop constraint api_tokens_scopes_ck;

alter table api_tokens
   add constraint api_tokens_scopes_ck check (
      cardinality(scopes) > 0
      and scopes <@ array['apps:read', 'apps:write', 'roles:manage', 'webhooks:manage',
                          'audit:read', 'data:api', 'apps:deploy',
                          'deployments:approve', 'plugins:manage']::text[]
   );
