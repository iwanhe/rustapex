-- Audit viewer (E07-013): filters by user and action read newest first.

create index audit_logs_actor_name_ix on audit_logs (actor, created_at desc);
create index audit_logs_action_ix     on audit_logs (action, created_at desc);

-- Personal API tokens may carry the new `audit:read` scope (ADMIN and AUDITOR).
alter table api_tokens
   drop constraint api_tokens_scopes_ck;

alter table api_tokens
   add constraint api_tokens_scopes_ck check (
      cardinality(scopes) > 0
      and scopes <@ array['apps:read', 'apps:write', 'roles:manage', 'webhooks:manage',
                          'audit:read']::text[]
   );
