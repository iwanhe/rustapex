# ADR-0043: The Builder reviews an AI change as a diff, and the reviewed document is what is saved

- Status: Accepted
- Date: 2026-12-31

## Context

Session 32 of Phase 5 finishes E13-001 (#74 part 2) and E08-014 (#81): a "Generate with AI"
dialog in the Builder with a diff preview and approval, and region generation inside the Page
Designer, with changes previewed before they are applied. [ADR-0042](0042-ai-drafts.md) gave the
server side: providers behind a trait, the validate-and-correct loop, guards on what AI may not
change, the `ai:generate` permission, and results that are proposals unless `save: true`.

Two questions were open. What does the user approve: a description, or a document? And how is a
region request kept to the page the user is designing, when the model answers with a whole
application?

## Decision

1. **Propose, review, then save the reviewed document.** The dialog asks the server for a
   proposal (`POST /api/v1/applications/{slug}/ai` with `save: false` and the `If-Match` of the
   version shown). The Next.js Server Action diffs the proposal against that version with the
   revision diff of E08-013 (one row per changed component) and a line diff of the documents, and
   returns both. **Save to draft** sends the proposal back to a second Server Action that saves it
   with the ordinary draft save (`PUT …/draft`) and the same `If-Match`. The user approves what
   they saw; the model is not asked again, so the saved draft cannot differ from the preview.
   A draft that changed in between answers 412 at either step.
2. **The save is an ordinary draft save.** The document comes back from the browser, so the Rust
   server validates it again like any draft (schema, semantics, `apps:write`, CSRF, and the
   `update` audit row of `application_draft`). A user who edits the hidden field gains nothing
   they could not do in the Page Designer; the AI guards apply to what the model wrote, the
   validation to what is saved. Nothing is published.
3. **Page scope on the server.** A request may name a `page`. The prompt then asks for a change
   of that page only, and a new guard compares the result with the version it started from: the
   page keeps its id and its place among the pages, and everything outside it (other pages, the
   menu, the application settings, datasources) must be exactly as it was. Any other change goes
   back to the model with the path `/` and, if it persists, the request ends in 422
   `ai_draft_invalid`. An unknown page answers 404 before the model is asked. The Page Designer's
   "Generate regions with AI" is the same dialog with the page set; `rustapex app ai --app S
   --page P` does the same from the CLI.
4. **The dialog only shows where it can work.** `GET /api/v1/ai` (needs `apps:read`) says whether
   AI is on, the provider and model by name, the prompt and table limits, and whether the caller
   holds `ai:generate` and `apps:write`. It never returns a key, an address or a secret name. The
   Builder hides the dialog when the user may not ask, says so when AI is off, and still relies on
   the server's checks for every request.
5. **What the user sees before asking.** The dialog names the model and states what is sent: the
   description, the application's metadata and the structure of the tables named, never rows; and
   what AI may not change.

## Consequences

- An approved change costs one model request; trying again costs another. A proposal lives only in
  the dialog; closing it or **Discard** drops it, and nothing was saved.
- The AI change is one draft save, so the Builder's undo history (E08-011) does not hold it; the
  version history and the revision diff show it, and rollback restores an earlier revision.
- The page guard is strict: a region that needs a new list of values or a menu entry elsewhere in
  the application is refused under page scope; the whole-application dialog can make that change.
- Proposals travel to the browser and back as JSON (up to 4 MB, inside the Server Action limit).
