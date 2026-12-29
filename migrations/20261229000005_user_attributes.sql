-- Attributes of an application's users (E07-012, ADR-0029).
--
-- Row policies compare columns with them ("only rows of your own department"). The names are
-- declared in the application's metadata; an administrator sets the values. One row per value.

create table user_attributes (
   user_id         uuid          not null references platform_users (id) on delete cascade,
   application_id  uuid          not null references applications (id) on delete cascade,
   name            varchar(63)   not null,
   value           varchar(200)  not null,
   granted_by      varchar(200)  not null,
   granted_at      timestamptz   not null default now(),
   constraint user_attributes_pk primary key (user_id, application_id, name, value)
);

create index user_attributes_application_ix on user_attributes (application_id);
