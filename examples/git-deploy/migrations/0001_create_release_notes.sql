-- Release notes, one row per product version. Forward only: never edit this file once it has
-- been deployed; add 0002_… instead (ADR-0033).
create table release_notes (
   id           bigint        generated always as identity primary key,
   product      varchar(100)  not null,
   version      varchar(50)   not null,
   title        varchar(200)  not null,
   released_on  date          not null default current_date,
   constraint release_notes_uk unique (product, version)
);
