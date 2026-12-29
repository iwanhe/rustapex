-- Uploaded files of file items (E06-015, ADR-0037). The content lives in the file storage
-- (a directory or an S3-compatible bucket) under the file's id; this table is the reference:
-- which application, page and item it was uploaded for, by whom, its checked type and size.
-- An application row stores only the id.

create table stored_files (
   id             uuid          primary key,
   application_id uuid          not null references applications (id) on delete cascade,
   page_id        varchar(100)  not null,
   item           varchar(100)  not null,
   name           varchar(255)  not null,
   content_type   varchar(100)  not null,
   size_bytes     bigint        not null check (size_bytes > 0),
   sha256         char(64)      not null,
   storage        varchar(10)   not null check (storage in ('local', 's3')),
   uploaded_by    varchar(200)  not null,
   uploaded_by_id uuid          references platform_users (id) on delete set null,
   created_at     timestamptz   not null default now()
);

create index stored_files_application_ix on stored_files (application_id, created_at);
