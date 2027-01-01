# ADR-0048: Writing and process REST endpoints run a declared process like a form submit

- Status: Accepted
- Date: 2027-01-01

## Context

E11-007 (#163) continues ADR-0032, whose custom endpoints only read. Callers also need to create,
change and delete records through an API shaped for them, not only through generated resources
(ADR-0031), and to start or cancel an approval. The acceptance criterion: a writing endpoint
honours roles, row policies, validation and audit like a form submit. Row policies separate
reading and writing since ADR-0047, so writes can use them as they are.

## Decision

1. **One list, a method.** `rest_api.endpoints` (schema 1.10) takes `method`: `get` (the default,
   as before) reads `source`; `post`, `put` and `delete` run a `process` and have no query. The
   path stays `/api/v1/rest/{app}/v{version}/{name}`; another method than the declared one is
   `405`.
2. **Two processes.** `write` writes one record of a table: `post` creates it, `put` updates and
   `delete` deletes the record whose primary key is the `key` parameter. `values` maps each written
   column to a parameter, a fixed value or the caller's user name. The primary key is never
   written. `workflow` submits a record for approval or cancels its approval (`post`), with an
   optional comment parameter.
3. **Parameters from the body.** A JSON object whose members are declared parameters, checked
   against their type (`string`, `integer`, `number`, `boolean`, `date`; a number may be sent as
   text and stays exact); `null` or an empty string is "not given". A `delete` may send them as the
   query string. Unknown members are refused.
4. **The form submit's order.** Roles, then required parameters and `validations` (the page
   validation types, `item` naming a parameter), all failures at once as `422
   validation_failed` with nothing written, then the process. A `write` runs through `FormAccess`
   over the named columns: one transaction, row policies for reading and writing (outside the read
   rows `404`, read-only or moved outside `403` and audited `row_denied`), the audit record before
   the commit. A `workflow` takes the checks of the workflow buttons, a writable record included.
5. **Publish and OpenAPI.** Semantic checks: the method fits the process, `key` and `values` name
   declared parameters, a `delete` writes no values, a workflow exists, the datasource is writable.
   The catalogue check finds the table and every written column. The OpenAPI document gets one
   operation per endpoint with a request body schema of its parameters.

## Alternatives

- **A separate `rest_api.processes` list.** Two places for one path and version; the method is the
  natural switch.
- **Arbitrary SQL or PL/SQL in a process.** Nothing could check row policies or audit it; writes
  stay declarative (ADR-0008).
- **Queueing application jobs now.** Application-defined jobs do not exist yet (#164, ADR-0026); an
  endpoint process that enqueues one comes with them (`enqueue`, ADR-0049).

## Consequences

- An endpoint writes one record per call; batches go through editable grids or several calls.
- Dynamic actions and page processes do not run for endpoints: validations are the endpoint's own.
- A write policy on a status column also stops a `put` from moving a record out of that status,
  as for forms (ADR-0047).
