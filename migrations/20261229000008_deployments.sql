-- Application deployments (E10-006, ADR-0033). One row per deployment of a package
-- (`rustapex app deploy`), successful or not. The data-model migrations and seed scripts a
-- deployment runs are recorded in `rustapex_schema_history` inside each application datasource,
-- in the same transaction as the scripts; `scripts` here repeats what each deployment did.

create table application_deployments (
   id              uuid          primary key,
   workspace_id    uuid          not null references workspaces (id),
   application_id  uuid          references applications (id),
   slug            varchar(63)   not null,
   version         varchar(64)   not null,
   package_digest  varchar(80)   not null,
   status          varchar(20)   not null,
   revision        integer,
   scripts         jsonb         not null default '[]'::jsonb,
   error           text,
   deployed_by     varchar(200)  not null,
   started_at      timestamptz   not null,
   finished_at     timestamptz   not null default now(),
   constraint application_deployments_status_ck check (status in ('succeeded', 'failed'))
);

create index application_deployments_slug_ix on application_deployments (workspace_id, slug, started_at desc);

-- Deploying runs SQL against application databases: the new permission `apps:deploy` (ADMIN).
alter table api_tokens
   drop constraint api_tokens_scopes_ck;

alter table api_tokens
   add constraint api_tokens_scopes_ck check (
      cardinality(scopes) > 0
      and scopes <@ array['apps:read', 'apps:write', 'roles:manage', 'webhooks:manage',
                          'audit:read', 'data:api', 'apps:deploy']::text[]
   );
