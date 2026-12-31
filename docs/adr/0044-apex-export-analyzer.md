# ADR-0044: The APEX analyzer reads the SQL export without running it and reports in five categories

- Status: Accepted
- Date: 2026-12-31

## Context

Session 33 of Phase 5 covers E13-002 (#75): analyse an Oracle APEX application export, map each
object type to RustAPEX, and write a migration report in five categories (fully supported, with
changes, manual, unsupported, security review). Phase 5's acceptance asks that a sample APEX
export produces a migration report with categorised defects, in CI. The Phase 5 plan (ROADMAP,
Dec 31, 2026) fixed the boundaries: the input is the SQL export, as one file or split; readable
YAML exports and APEXlang come later; fixtures in the repository are synthetic and real exports
are tested locally only, never committed; the analyzer lives in this repository and writes a
versioned JSON report that APEX2NEXT reads (its contract is Session 35); PL/SQL is not
converted and is reported as manual conversion. The importer (#76) is Session 34.

## Decision

1. **A crate of its own, no database.** `rustapex-apex` depends on nothing but `serde`,
   `serde_json` and `thiserror`. `rustapex apex analyze <file-or-directory>` runs it without a
   server or a database.
2. **Read, never run.** An export is a SQL*Plus script of anonymous blocks calling
   `wwv_flow_imp*.create_*` (APEX 20.2 and later) or `wwv_flow_api.create_*` (earlier). A small
   lexer (comments, `'…'` and `q'[…]'` literals, names, numbers) and parser keep those calls with
   their named arguments. Only literals are evaluated: `||`, `chr(n)`, `unistr('…')`,
   `wwv_flow_string.join(wwv_flow_t_varchar2(…))`, the last argument of `nvl(…)` and the number
   in `wwv_flow_imp.id(n)`. Everything else stays opaque. Nesting is bounded (32), the input is
   capped (256 MiB, 20,000 files), symbolic links are not followed, and bytes that are not UTF-8
   are replaced.
3. **Split exports.** A directory is read as all its `.sql` files in path order. A component
   belongs to the page whose `create_page` came last in the same file, or to the page it names
   (`p_page_id`, `p_flow_step_id` in older exports).
4. **One finding per component, one category each.** Pages, regions (by `p_plug_source_type`),
   items (by `p_display_as`), buttons, validations, processes, computations, dynamic action
   steps, lists of values, authorization and authentication schemes, navigation lists,
   application items and processes, plug-ins, REST data sources, automations and themes each get
   the category of what they need, with the RustAPEX component they become (`region:report`,
   `item:select`, …), a message, and the file and line. A component's category is the highest
   that applies: SQL that calls the APEX API or PL/SQL is **manual**; binds that are not items of
   the page (RustAPEX binds the page's items and `:APP_USER`), `v('…')` and `#OWNER#` make it
   **with changes**. PL/SQL (processes, validations, sources, defaults, dynamic content,
   authorization functions) is never converted.
5. **Security review on top.** Besides its own category, a component gets **security review**
   findings for a public page, output that is not escaped, SQL or PL/SQL with substitution
   strings (`&ITEM.`, open to SQL injection), dynamic SQL (`execute immediate`, `dbms_sql`), and
   every authorization and authentication scheme, whose rules have to be recreated as RustAPEX
   roles and sign-in.
6. **The report.** JSON with `format: "rustapex-apex-analysis"` and `version: 1`, the
   application (id, name, alias, APEX release, owner, pages), the files read, counts per
   category and per kind of component, and the findings ordered by file and line. It holds no
   timestamps and no SQL text, so it is reproducible and does not copy code out of the export.
   The Markdown rendering is for people; names from the export are put in code spans that they
   cannot break out of. `--fail-on <category>` exits 1 for CI.
7. **Synthetic fixture.** `examples/apex/f100.sql` is written by hand to hit all five categories
   and both export forms (one file and, in the tests, split), and is not taken from a real
   application.

## Consequences

- The report is exact only for what the export says literally; a value built at install time
  (`wwv_flow_application_install.get_*`) counts by its default. The importer (Session 34) uses
  the same parser, so the report and the import agree.
- Mapping rules are code in one module (`analyze.rs`); a new APEX type is reported as
  unsupported (regions, plug-ins) or with changes (items) until it gets a rule.
- APEX `.zip` downloads are unzipped first; YAML exports and APEXlang are later work.
- Version 1 of the JSON may gain fields; Session 35 publishes its JSON Schema as the APEX2NEXT
  contract.
