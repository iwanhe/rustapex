# ADR-0046: The migration report is a versioned JSON contract with a schema, an example and a checker

- Status: Accepted
- Date: 2026-12-31

## Context

Session 35 of Phase 5 covers E13-004 (#77): the interface between the APEX analyzer and the
targets that read its report, RustAPEX and APEX2NEXT (PANDAWA's generator of Next.js
applications). ADR-0044 already writes the report as JSON with `format:
"rustapex-apex-analysis"` and `version: 1`, but the fields were described only in prose, so a
reader in another repository and another language had nothing to test against, and nothing in
this repository stopped a change to the analyzer from breaking them. The issue asks for a
documented contract and an example, positive and negative tests, and CI. The session also closes
Phase 5's acceptance in CI.

## Decision

1. **A JSON Schema is the contract.** `schema/apex-analysis/v1/report.schema.json` (draft
   2020-12, like the metadata and plug-in schemas) describes every field the analyzer writes:
   `format` and `version` as constants, `generator`, `application`, `source` (files read and
   calls found), `summary` and `by_object` counts, and the findings with their category, kind of
   component, APEX type, name, page, RustAPEX target, message, file and line. Kinds and targets
   are lower-case names, so a reader can use them as keys and never has to escape them.
2. **Open for additions, closed for changes.** Objects allow fields the schema does not name,
   and a kind of component a reader does not know counts as `other`. Within version 1 fields may
   be added, never removed, renamed or given another meaning; a breaking change is version 2,
   in a schema of its own (`schema/apex-analysis/v2`), and the analyzer then writes the version
   a reader asks for. Readers check `format` and `version` before anything else.
3. **What a schema cannot say is checked too.** `rustapex_apex::check_report` validates against
   the schema and then checks that the summary and each `by_object` entry are the counts of the
   findings listed, that every kind in the findings has its counts and no counts are left over,
   and that every finding names a file in `source.files`. It returns every problem with its JSON
   path. `rustapex apex check <report.json>` runs it and exits 1 on a problem, so a reader's CI
   can check a report before trusting it; `rustapex apex schema` prints the schema. The schema
   is embedded in the binary, so the check needs no network and no checkout.
4. **The example is generated, not written by hand.** `examples/apex/f100.report.json` is the
   report of the synthetic `examples/apex/f100.sql`. A test compares it with what the analyzer
   writes now (all but `generator`, which names the version that wrote it), so the example
   cannot drift; `RUSTAPEX_UPDATE_APEX_EXAMPLE=1` writes it again after an intended change. The
   same test checks the example against the contract, and the analyzer's own output is checked
   in every test run.
5. **Negative tests** change one thing each in a valid report (another format or version, a
   missing section, an unknown category, line 0, a page as text, an upper-case kind, a target
   with markup, no files, counts that do not add up, counts for a kind with no finding, a kind
   without counts, a finding in a file not read) and expect a problem at that path; unknown
   fields must pass.
6. **Phase 5 acceptance in CI.** The Rust job runs the APEX acceptance as steps of their own:
   analyze the sample, check the report and the committed example, import the sample and validate
   the draft. With the tests already in CI (fake AI provider, Oracle 23ai Free and 21c XE), each
   of Phase 5's criteria has a named check, listed in ROADMAP.

## Consequences

- APEX2NEXT, or any other reader, can validate its input with the schema alone or with
  `rustapex apex check`, and can test its own code against the committed example.
- A change to the analyzer that touches the report shows up as a failing example test and has to
  be made on purpose; one that breaks the contract also fails the schema test.
- No timestamps and no SQL are in the report (ADR-0044), so the example is stable and holds no
  code from an export.
- The schema does not describe the Markdown report or the importer's notes; those are for people
  and may change.

## Alternatives considered

- **Rust types as the contract (serde only).** Not readable from TypeScript or Python, and a
  field change compiles cleanly.
- **`additionalProperties: false`.** Every addition would break readers; open objects with a
  version for breaking changes is the usual way for a file format.
- **A hand-written example.** It would drift from the analyzer; generating it and testing that it
  is current keeps it true.
