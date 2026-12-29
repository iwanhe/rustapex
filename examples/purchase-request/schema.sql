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

-- Schema 1.5 (E06-015): the request's attachment, a reference to a file in RustAPEX's file
-- storage (never the content).
alter table purchase_requests add column if not exists attachment_id uuid;

-- Schema 1.5 (E06-010): the request's lines, edited in place in an editable grid.
create table if not exists purchase_request_lines (
   id bigint generated always as identity primary key,
   request_id bigint not null references purchase_requests (id) on delete cascade,
   item varchar(100) not null,
   quantity numeric(12, 0) not null check (quantity > 0),
   unit varchar(10) not null default 'PCS' check (unit in ('PCS', 'BOX', 'UNIT', 'HOUR')),
   unit_price numeric(15, 0) not null default 0 check (unit_price >= 0)
);

create index if not exists purchase_request_lines_request_ix on purchase_request_lines (request_id);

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

-- Two lines for each of the first five demo requests.
insert into purchase_request_lines (request_id, item, quantity, unit, unit_price)
select r.id, l.item, l.quantity, l.unit, l.price
  from (select id from purchase_requests order by id limit 5) r
 cross join (values ('Laptop 14 inch', 2, 'UNIT', 15000000), ('Docking station', 2, 'UNIT', 2500000))
       as l (item, quantity, unit, price)
 where not exists (select 1 from purchase_request_lines);
