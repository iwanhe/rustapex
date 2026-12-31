# Synthetic APEX export

`f100.sql` is a hand-written Oracle APEX 23.2 export of a small "Asset Register" application,
made for the migration analyzer (E13-002). It is not taken from a real application and is not
meant to be installed. It covers all five report categories:

```bash
rustapex apex analyze examples/apex/f100.sql
```

See [docs/APEX-MIGRATION.md](../../docs/APEX-MIGRATION.md).
