-- Saved settings of interactive reports, per user (E06-013, ADR-0030).
--
-- Search, sort, column filters and shown columns of one `interactive_report` region, as the
-- rows endpoint takes them. Region ids are unique in an application. Written only after the
-- server ran the report once with the settings for that user.

create table report_settings (
   user_id         uuid          not null references platform_users (id) on delete cascade,
   application_id  uuid          not null references applications (id) on delete cascade,
   region_id       varchar(100)  not null,
   settings        jsonb         not null,
   updated_at      timestamptz   not null default now(),
   constraint report_settings_pk        primary key (user_id, application_id, region_id),
   constraint report_settings_object_ck check (jsonb_typeof(settings) = 'object')
);

create index report_settings_application_ix on report_settings (application_id);

comment on table report_settings is 'Saved interactive report settings per user (docs/adr/0030-interactive-reports.md)';
