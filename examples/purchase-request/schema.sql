-- Purchase Request reference application (E04-014): data model and demo data.
--
-- Applied to the *application* datasource (`RUSTAPEX_DB_PRIMARY`), not the platform database
-- migrations: RustAPEX metadata describes tables that the application owns. Idempotent, so
-- `setup.sh` can run it again; demo rows are only inserted into an empty table.

create table if not exists departments (
   code varchar(10) primary key,
   name varchar(100) not null unique
);

insert into departments (code, name) values
   ('FIN', 'Finance'),
   ('HR', 'Human Resources'),
   ('IT', 'Information Technology'),
   ('MKT', 'Marketing'),
   ('OPS', 'Operations'),
   ('PRC', 'Procurement')
on conflict (code) do nothing;

create sequence if not exists purchase_request_number_seq;

create table if not exists purchase_requests (
   id bigint generated always as identity primary key,
   request_number varchar(20) not null unique
      default ('PR-' || lpad(nextval('purchase_request_number_seq')::text, 5, '0')),
   request_date date not null default current_date,
   department varchar(10) not null references departments (code),
   description varchar(200) not null,
   amount numeric(15, 0) not null check (amount > 0),
   status varchar(20) not null default 'DRAFT'
      check (status in ('DRAFT', 'SUBMITTED', 'APPROVED', 'REJECTED')),
   created_at timestamptz not null default now()
);

create index if not exists purchase_requests_request_date_ix on purchase_requests (request_date);

-- 40 demo requests (two report pages of 25), dated relative to today.
insert into purchase_requests (request_date, department, description, amount, status)
select current_date - g,
       (array['FIN', 'HR', 'IT', 'MKT', 'OPS', 'PRC'])[1 + g % 6],
       (array['Laptops', 'Office chairs', 'Printer toner', 'Training', 'Software licences',
              'Travel', 'Server rack', 'Stationery'])[1 + g % 8] || ' batch ' || g,
       250000 * g,
       (array['DRAFT', 'SUBMITTED', 'APPROVED', 'REJECTED'])[1 + g % 4]
  from generate_series(1, 40) g
 where not exists (select 1 from purchase_requests);
