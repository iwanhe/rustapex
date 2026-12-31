-- AI drafts of application metadata (E13-001, ADR-0042): asking the AI provider is its own
-- permission, `ai:generate` (ADMIN and DEVELOPER), so an API token needs the scope by name.
alter table api_tokens
   drop constraint api_tokens_scopes_ck;

alter table api_tokens
   add constraint api_tokens_scopes_ck check (
      cardinality(scopes) > 0
      and scopes <@ array['apps:read', 'apps:write', 'roles:manage', 'webhooks:manage',
                          'audit:read', 'data:api', 'apps:deploy',
                          'deployments:approve', 'plugins:manage', 'ai:generate']::text[]
   );
