# Risk Register

| ID | Risk | Severity | Mitigation | Status after WP-00 |
|---|---|---|---|---|
| R01 | Scope too large | Critical | Fixed MVP scope (ROADMAP), capability milestones | Scope guard documented |
| R02 | Metadata schema churn | High | `schema_version`, migrations, generated TS types | Versioned v1.0, CI drift check |
| R03 | Dynamic SQL security | Critical | Bind variables, query builder, SQL validation | Policy in ADR-0008; identifiers restricted by schema |
| R04 | Oracle compatibility complexity | High | Separate adapter crate | Read-only adapter crate; generated SQL per dialect; writes refused by validation (ADR-0041) |
| R05 | Page Designer complexity | High | Constrained canvas first | Spec in PAGE-DESIGNER.md |
| R06 | Runtime component inconsistency | High | One component contract (schema ↔ Rust ↔ TS registry) | Registry test covers all schema types |
| R07 | Arbitrary code execution | Critical | No unrestricted code in metadata | Enforced + tested (ADR-0005) |
| R08 | Workflow engine too complex | High | Sequential approval first | Phase 3 |
| R09 | Dependency bloat | Medium | Modular crates, cargo-deny | Only crates needed now exist |
| R10 | Low developer adoption | High | CLI, examples, documentation | CLI + 2 examples + docs |
| R11 | Metadata not Git-friendly | High | YAML export, canonical form | Round trip verified by checksum |
| R12 | Invalid AI-generated metadata | High | Schema + security validator | AI output goes through schema, semantic and catalogue validation plus guards on datasources, sign-in, row policies, REST and plugins; three corrections at most; saved only as a draft, never published (ADR-0042) |
| R13 | Multi-tenant security | Critical | Tenant isolation testing | Workspace column on every tenant table |
| R14 | Oracle driver complexity | High | Early POC, optional adapter | POC on Oracle's pure-Rust driver, pinned beta, tested on 23ai and 21c in CI (ADR-0041) |
| R15 | Becoming an APEX clone | High | Focus on modern enterprise use cases | Product vision |
