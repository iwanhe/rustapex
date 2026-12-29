-- Environments and approved deployments (E10-007, ADR-0034). A deployment records the
-- environment it ran in, its kind (a package, or a rollback to an earlier revision), the
-- package itself (so another environment can be given exactly the same one), where it was
-- promoted from, and, where the server requires approval, who decided and when. A pending
-- deployment has run nothing yet and has no finish time.

alter table application_deployments
   add column environment      varchar(63)   not null default 'development',
   add column kind             varchar(20)   not null default 'package',
   add column package          jsonb,
   add column target_revision  integer,
   add column promoted_from    jsonb,
   add column requested_by_id  uuid          references platform_users (id),
   add column decided_by       varchar(200),
   add column decided_by_id    uuid          references platform_users (id),
   add column decided_at       timestamptz,
   add column decision_comment text,
   alter column package_digest drop not null,
   alter column finished_at drop not null,
   alter column finished_at drop default;

alter table application_deployments
   drop constraint application_deployments_status_ck;

alter table application_deployments
   add constraint application_deployments_status_ck
      check (status in ('pending', 'rejected', 'succeeded', 'failed')),
   add constraint application_deployments_kind_ck
      check (kind in ('package', 'rollback')),
   add constraint application_deployments_finished_ck
      check ((status = 'pending') = (finished_at is null)),
   add constraint application_deployments_target_ck
      check ((kind = 'rollback') = (target_revision is not null)),
   add constraint application_deployments_package_ck
      check (kind = 'rollback' or package_digest is not null);

-- At most one deployment of an application waits for approval at a time.
create unique index application_deployments_pending_uk
   on application_deployments (workspace_id, slug) where status = 'pending';

-- Approving deployments is its own permission: `deployments:approve` (ADMIN).
alter table api_tokens
   drop constraint api_tokens_scopes_ck;

alter table api_tokens
   add constraint api_tokens_scopes_ck check (
      cardinality(scopes) > 0
      and scopes <@ array['apps:read', 'apps:write', 'roles:manage', 'webhooks:manage',
                          'audit:read', 'data:api', 'apps:deploy',
                          'deployments:approve']::text[]
   );
