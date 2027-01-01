-- Application jobs and re-queueing dead jobs (E02-008, ADR-0049).
--
-- A job queued for an application (its scheduled runs and the runs its endpoints queue) names
-- it, so the application's jobs can be listed and go with it. A dead job can be queued again
-- by a user with `jobs:manage`; the trail records it as `requeued`.
alter table jobs
   add column application_id uuid references applications (id) on delete cascade;

create index jobs_application_ix on jobs (application_id, created_at desc)
   where application_id is not null;

alter table job_events
   drop constraint job_events_event_ck;

alter table job_events
   add constraint job_events_event_ck
      check (event in ('enqueued', 'started', 'succeeded', 'retry', 'expired', 'dead',
                       'requeued'));

-- Queueing a dead job again is its own permission: `jobs:manage` (ADMIN).
alter table api_tokens
   drop constraint api_tokens_scopes_ck;

alter table api_tokens
   add constraint api_tokens_scopes_ck check (
      cardinality(scopes) > 0
      and scopes <@ array['apps:read', 'apps:write', 'roles:manage', 'webhooks:manage',
                          'audit:read', 'data:api', 'apps:deploy',
                          'deployments:approve', 'plugins:manage', 'ai:generate',
                          'jobs:manage']::text[]
   );

-- A plugin job's invocations name the job (`job:<id>`) where a step's name its page.
alter table plugin_invocations
   alter column page_id type varchar(100);
