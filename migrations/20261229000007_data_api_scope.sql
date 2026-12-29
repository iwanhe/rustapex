-- API tokens may carry the scope `data:api`: the application REST API (E11-001, ADR-0031).
-- Every user may hold it; the application's roles decide what a call reaches.

alter table api_tokens
   drop constraint api_tokens_scopes_ck;

alter table api_tokens
   add constraint api_tokens_scopes_ck check (
      cardinality(scopes) > 0
      and scopes <@ array['apps:read', 'apps:write', 'roles:manage', 'webhooks:manage',
                          'audit:read', 'data:api']::text[]
   );
