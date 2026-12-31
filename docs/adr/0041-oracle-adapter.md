# ADR-0041: Oracle datasources go through Oracle's pure-Rust driver and are read-only

- Status: Accepted
- Date: 2026-12-31

## Context

Session 29 of Phase 5 covers the first part of E05-010 (#73: evaluate drivers; connection, query
with binds, schema discovery, NUMBER/DATE/TIMESTAMP/CLOB; Oracle 19c+ in CI; a decision ADR). The
second part (Session 30) wires Oracle datasources into the metadata schema and the runtime.

Application datasources are PostgreSQL only. The adapter contract (`rustapex-db`, ADR-0008) was
built so other databases could be added as separate crates. Risks R04 and R14 name Oracle's
compatibility and driver complexity; until now the plan assumed a driver on Oracle's C client
(ODPI-C or OCI), which needs Oracle Instant Client on every machine that runs the server.

The main target is reading data that lives in Oracle applications, Oracle E-Business Suite above
all. In such an ERP, data is written through the ERP's own APIs and interfaces, never straight
into its tables. When Phase 5 was planned (ROADMAP, Dec 31, 2026) Oracle datasources were made
read-only for this phase.

## Decision

### Driver

1. **`oracledb`, Oracle's own Rust driver.** Four drivers were compared:

   | Crate | Kind | Client libraries | Notes |
   | --- | --- | --- | --- |
   | `oracledb` 26.0.0-beta.7 | pure Rust, by Oracle (github.com/oracle/rust-oracledb) | none | beta; blocking API; connects to 12c, 18c, 19c, 21c and 26ai; UPL-1.0 or Apache-2.0 |
   | `oracle` 0.6.3 | ODPI-C binding | Instant Client | mature, last release Jan 2025; blocking API |
   | `sibyl` 0.7.1 | OCI binding | Instant Client | async; one maintainer |
   | `oracle-rs` 0.1.7 | pure Rust | none | early; one maintainer |

   `oracledb` needs no Oracle Client libraries, so the server stays one static binary and one
   image, CI needs nothing but a database container, and no Instant Client licence or download is
   involved. It is maintained by the team behind python-oracledb, whose thin mode follows the same
   design. The proof of concept ran every test against Oracle Database 23ai Free and 21c Express
   Edition. The plan's assumption of a separate `-oracle` server image for Instant Client therefore
   falls away; Session 30 decides whether the adapter is built by default or behind a cargo
   feature.
2. **The beta is pinned exactly** (`=26.0.0-beta.7`) and only `rustapex-db-oracle` depends on it.
   An upgrade is a reviewed change that runs the Oracle tests. If the driver stalls before 1.0,
   `oracle` (ODPI-C) is the fallback behind the same adapter; only this crate would change.
3. **Blocking calls run on Tokio's blocking pool.** The driver is synchronous. Each call takes a
   connection from a small pool of the adapter's own (a semaphore with an acquire timeout, idle
   connections pinged after a minute) and runs on `spawn_blocking`. The driver's own pool is not
   used: it waits without a time limit for a free connection. A connection that failed at the
   network level or timed out is closed instead of returned.

### Read-only

4. **Only queries reach the database.** A statement the driver does not parse as a query is
   refused before it is sent; `execute` and `run_script` are refused; every call ends with a
   rollback. Describing a statement only parses it and is refused for anything but a query,
   because parsing DDL runs it.
5. **Transactions are `set transaction read only`.** The database refuses changes and row locks
   in them (ORA-01456), and all their queries see one snapshot. Single queries do not use it,
   because Oracle refuses a read-only transaction's query on a table whose definition changed in
   the last few seconds (ORA-01466), which on a busy ERP (online patching) would fail reports at
   random.
6. **The datasource user holds `READ` grants only.** That is the real boundary: `READ`, unlike
   `SELECT`, does not allow `select … for update`, and it gives no rights to change data. The
   adapter's checks are a second layer, not a replacement.

### Types and names

7. **Type mapping.** `NUMBER(p)` with p ≤ 18 and `BINARY_INTEGER` read as `int`; other `NUMBER`
   (including `count(*)`, which is an unconstrained `NUMBER`) as `decimal`, and a value beyond
   28 digits as its exact digits in text; `BINARY_FLOAT` and `BINARY_DOUBLE` as `float`;
   character types, `CLOB`, `NCLOB`, `LONG` and `ROWID` as `text`; `DATE` and `TIMESTAMP` as
   `timestamp` (an Oracle `DATE` has a time of day); `TIMESTAMP WITH [LOCAL] TIME ZONE` as
   `timestamp_tz` in UTC; `BOOLEAN` as `bool`; `RAW` as hexadecimal text. Other types (intervals,
   objects, `BLOB`, `JSON`, vectors) are refused with the column's name.
8. **Binding.** Values are always bound (ADR-0008). `bool` binds natively from 23ai on and as 1/0
   before; `null` binds as a `VARCHAR2` null that Oracle converts; UUIDs and JSON bind as text.
   Oracle cannot describe the type of a bind variable, so `describe_query` reports every
   parameter as `VARCHAR2`, the way Oracle APEX binds page items, and Oracle converts it.
9. **Positional binds are per occurrence.** A positional bind (`:1`) takes one value for each
   place it appears, so a name used twice in metadata SQL (`:P1_X is null or col = :P1_X`) takes
   two values: Session 30 renders Oracle SQL with `NamedQuery::render`, not `render_by_name`.
10. **Names are exact.** `Dialect::Oracle` quotes identifiers like PostgreSQL but refuses a name
    with a double quote in it (Oracle cannot escape one) and allows 128 bytes (Oracle 12.2 and
    later). Unquoted Oracle names are stored in upper case, so tables are `ORDERS`, not `orders`.
11. **Discovery reads the `ALL_*` views**: tables (without nested, secondary, dropped and overflow
    tables) and views, columns in order with the type spelled like result metadata
    (`NUMBER(12,2)`, `VARCHAR2(50)`), nullability, defaults and identity columns, virtual columns,
    the primary key and single-column foreign keys. With no schema, every schema not maintained by
    Oracle is listed and `describe_table` uses the session's current schema.

### Connections

12. **Settings** come as an Easy Connect string, user and password, or as
    `oracle://user:password@host:port/service` (percent-encoded). Errors and `Debug` output never
    contain the password or the URL. Wrong credentials and an unreachable server are
    `Unavailable`; ORA-01013 and the driver's call timeout are `Timeout` (30 s by default per
    round trip; a transaction can set its own); ORA- constraint errors map to constraint kinds.

### Runtime (Session 30)

13. Until Session 30, the PostgreSQL-specific parts of generated SQL (contains filters, row
    policies) refuse on an Oracle dialect instead of emitting PostgreSQL syntax, and statements of
    the `postgres` SQL dialect are refused on an Oracle datasource.

## Consequences

- Oracle needs no extra software beside the server; CI tests the adapter against 23ai Free and
  21c XE on every pull request (`ORACLE_URL`). Without `ORACLE_URL` the Oracle tests return early.
- 19c, the release under most Oracle EBS 12.2 installations, is not in CI because its images need
  an Oracle Container Registry login. It is tested by hand: run
  `ORACLE_URL=oracle://user:password@host:1521/service cargo test -p rustapex-db-oracle` with a
  user that can create tables in its own schema.
- The driver is a beta with a fast-moving API; it is pinned and isolated in one crate.
- Session 30 still has to make the data layer's generated SQL dialect-aware (paging with
  `offset … fetch next`, `instr` instead of `strpos`, no `::text` casts, row-policy lists without
  `jsonb`), add the `oracle` datasource type and SQL dialect to the metadata schema, and refuse
  forms, grids and other writes on Oracle datasources in validation.
- Writing to Oracle is out of scope for Phase 5. When it comes, it goes through the ERP's own
  APIs, through action plugins (ADR-0039) or a later ADR.
