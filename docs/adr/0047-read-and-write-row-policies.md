# ADR-0047: Read and write row policies, operators and fixed values

- Status: Accepted
- Date: 2027-01-01

## Context

E07-015 (#165) continues ADR-0029. A row policy limits reading and writing alike, and a condition
can only say that a column equals one of the viewer's values. Applications need rows a user may
see but not change: requesters read every request of their department but change only drafts,
and a locked record is read-only for everyone. The acceptance criterion: a user may read rows they
cannot change, and a write outside the write policy is refused with `403` and audited.

## Decision

1. **One policy, with `applies_to`** (schema 1.9). `applies_to: [read]`, `[write]` or both; omitted
   means both, so every 1.3–1.8 policy keeps its meaning and the migration only rewrites
   `schema_version`. We did not split a policy into read and write condition lists: policies
   already combine (all apply), so two policies say the same with less metadata.
2. **What a viewer may do.** They read the rows every read policy admits. They change (create,
   update, delete in forms, editable grids and the REST API; submit or cancel a workflow) the rows
   that every read *and* write policy admits. Write policies never limit reports, lists of values
   or queries.
3. **Answers.** A row outside the read policies is *not found* (`404`), as in ADR-0029: the viewer
   learns nothing. A row they can read but not change is refused with `403 forbidden` and audited as
   `row_denied`, with the row as they could read it and what they tried
   to write. The stored row is checked after the write, in its transaction, against both: a create
   or update that would leave it outside is rolled back, refused and audited the same way. A
   refused write is never recorded as a change. An editable grid batch with one refused row saves
   nothing.
4. **Operators and fixed values.** A condition takes `operator`: `in` (the default), `not_in`,
   `is_null`, `is_not_null`. `in` and `not_in` compare with exactly one of `attribute`,
   `username: true` and `values` (fixed strings, the same for every viewer); the null tests with
   none. Values are still compared as text and bound as one JSON array (ADR-0008); the SQL text
   does not depend on the values, so every limited viewer shares one statement and its cached
   description. Closed by default holds for the new operator: `not_in` with no values (a viewer
   without the attribute) admits no rows, and a null column matches neither `in` nor `not_in`.
5. **The data layer.** `RowRule` carries a `scope` (`All`, `Read`, `Write`). Query rendering,
   reports and lists of values apply only rules that limit reading; `FormAccess` checks write-only
   rules on the locked row before a change and on the stored row after it.
   `record_access` tells workflow actions whether a record is hidden, read-only or writable.

## Alternatives

- **Separate `read_conditions` and `write_conditions` in one policy.** Longer metadata for the same
  expressive power, and a second place where a condition can be forgotten.
- **More operators** (`like`, comparisons). Text comparison of numbers and dates would surprise;
  they can come with typed values later.
- **`404` for a row the viewer can read but not change.** It would contradict what they just read;
  `403` with an audit is what forms already answer for items a user may not change (ADR-0013).

## Consequences

- A write policy on a status column also stops a form from moving a record out of that status.
  Let the workflow's `status_column` move it; the engine is not limited by row policies.
- Deciding a workflow task is still not limited (ADR-0029).
- The `403` says only that the record cannot be changed; the audit record has the details.
- The Builder's Security tab edits policies and attribute names as draft edits and sets users'
  values on the live version through the attributes API (`roles:manage`). A policy saved there
  that needs schema 1.9 moves the draft to 1.9, as `rustapex_metadata::upgrade` would.
