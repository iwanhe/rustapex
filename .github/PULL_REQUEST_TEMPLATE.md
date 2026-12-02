## Summary

<!-- What does this change and why? Link the issue / backlog ID (e.g. E05-004, FR-DATA-006). -->

## Type

- [ ] feat  - [ ] fix  - [ ] docs  - [ ] refactor  - [ ] test  - [ ] chore  - [ ] security

## Checklist

- [ ] CI is green (fmt, clippy, tests, web lint/typecheck/test/build, security)
- [ ] Tests added or updated (positive **and** negative cases)
- [ ] Metadata schema changed? Rust model, semantic checks, `npm run gen:types`, docs updated
- [ ] New migration instead of editing a merged one
- [ ] No SQL string concatenation; authorization enforced server-side; no raw HTML from metadata
- [ ] No secrets, tokens or connection strings in code, logs or fixtures
- [ ] Docs / ADR updated if behaviour or architecture changed
