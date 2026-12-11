-- RustAPEX platform database — page session state (E04-007). Conventions: lowercase SQL,
-- 3-space indentation.

-- One row per signed-in session, application and page: the record the page is bound to and the
-- canonical values of its items. Written only by the server (the runtime UI never sends a
-- record key or the value of a hidden, read-only or display-only item), so a viewer cannot
-- change what they were not allowed to change. Rows go away with their session.
create table page_session_state (
   session_id      uuid           not null references sessions (id) on delete cascade,
   application_id  uuid           not null references applications (id) on delete cascade,
   page_id         varchar(100)   not null,
   revision        integer        not null,
   record_key      text,
   item_values     jsonb          not null default '{}'::jsonb,
   updated_at      timestamptz    not null default now(),
   constraint page_session_state_pk        primary key (session_id, application_id, page_id),
   constraint page_session_state_values_ck check (jsonb_typeof(item_values) = 'object')
);

comment on table page_session_state is 'Server-side page item state per session (docs/adr/0013-page-submit-pipeline.md)';
