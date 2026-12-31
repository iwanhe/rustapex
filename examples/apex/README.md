# Synthetic APEX export

`f100.sql` is a hand-written Oracle APEX 23.2 export of a small "Asset Register" application,
made for the migration analyzer (E13-002). It is not taken from a real application and is not
meant to be installed. It covers all five report categories:

```bash
rustapex apex analyze examples/apex/f100.sql
```

`f100.report.json` is its JSON report, the example of the contract APEX2NEXT reads
(E13-004, [ADR-0046](../../docs/adr/0046-migration-report-contract.md)). It is generated, and a
test keeps it equal to what the analyzer writes; after an intended change to the analyzer, write
it again with:

```bash
RUSTAPEX_UPDATE_APEX_EXAMPLE=1 cargo test -p rustapex-apex --test contract
rustapex apex check examples/apex/f100.report.json
```

See [docs/APEX-MIGRATION.md](../../docs/APEX-MIGRATION.md).
