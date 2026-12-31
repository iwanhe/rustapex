# AI Integration Architecture

AI is not a chatbot bolted on. It operates **on metadata through constrained tools**, and its
output goes through exactly the same validation as anything a human writes.

> Status: drafts through the API and CLI since Phase 5 Session 31 (E13-001,
> [ADR-0042](adr/0042-ai-drafts.md)): `POST /api/v1/ai/applications`,
> `POST /api/v1/applications/{slug}/ai` and `rustapex app ai`, off unless the server has a
> provider (`RUSTAPEX_AI_PROVIDER`). Since Session 32 the Builder's "Generate with AI" dialog
> proposes a change, shows it as a diff against the draft and saves exactly that document on
> approval; in the Page Designer it is limited to the page ([ADR-0043](adr/0043-ai-review-in-the-builder.md)).

## Use cases

Generate an application, page, form, report, SQL, validation or workflow · explain metadata ·
debug errors · generate test cases · convert Oracle APEX application metadata · refactor an
application.

## Flow

```text
User prompt
  → intent analysis
  → application context (current metadata, datasource catalogue, roles)
  → metadata generation (structured output constrained by the JSON Schema)
  → schema validation        ─┐ the same rustapex-metadata pipeline
  → semantic validation       │ used by the CLI and API
  → security validation      ─┘ (no code, allowlisted components, declared roles, secret refs)
  → preview (diff against the current draft, rendered with the runtime renderer)
  → user approval
  → save as draft (never auto-publish)
```

Validation issues are returned to the model with their JSON pointer paths for self-correction;
after a bounded number of attempts the user sees the remaining issues.

## Rules

1. AI produces **validated, structured metadata**, never code that is executed.
2. AI writes **drafts only**; publishing is a human action (and audited).
3. AI sees schema, metadata and table structure — not business data — unless the user explicitly
   grants it for a task.
4. Provider integration sits behind a trait (`rustapex-ai`): Anthropic through its official SDK,
   any OpenAI-compatible API (local models included), and a fake provider for tests; no
   provider is hard-wired, and none is on by default.
5. Some parts are a person's to change, whatever the prompt says: datasources, the application's
   id and slug, sign-in, row policies, the REST API and plugin steps (ADR-0042).

## Example

Prompt: *“Create an Asset Management application with asset register, locations, categories,
custodians, depreciation and disposal approval.”*

```text
Application
├── Asset Dashboard
├── Asset Register (form + report)
├── Asset Transfer (workflow)
├── Asset Disposal (approval)
└── Reports: by location, by category
```

## APEX migration with AI

The PANDAWA migration analyzer extracts APEX metadata (pages, regions, items, processes, SQL,
PL/SQL, authorization schemes); AI proposes the RustAPEX mapping per object and the migration
report classifies each object as fully supported, supported with changes, manual conversion,
unsupported, or security review required.
