# ADR-0042: AI drafts metadata through a provider trait, the same validation, and a human save

- Status: Accepted
- Date: 2026-12-31

## Context

Session 31 of Phase 5 covers the first part of E13-001 (#74): generate application, page, form
and report metadata from a prompt. Its acceptance criteria are that generated metadata always
passes validation before it is saved and that AI never publishes. The Phase 5 plan (ROADMAP,
Dec 31, 2026) fixed the boundaries: AI is off by default; providers are adapters behind a trait,
with Anthropic and OpenAI-compatible APIs (the latter covers local models such as Ollama); CI
uses a fake provider and needs no key; AI sees the schema, the metadata and table structure,
never row data; generating needs its own permission; AI saves drafts only and never publishes.
The Builder dialog with a diff preview (#74 part 2, #81) is Session 32.

[AI-ARCHITECTURE.md](../AI-ARCHITECTURE.md) describes the flow. Risk R12 is invalid AI-generated
metadata.

## Decision

### Providers

1. **A `Provider` trait in a new crate, `rustapex-ai`.** One prompt (instructions plus one user
   message) in, one reply out. Three implementations:
   - `AnthropicProvider`: Claude through **Anthropic's official Rust SDK** (`anthropic` 0.5, a
     public beta, which needs Rust 1.94.1; the workspace MSRV moves there). The client reads its
     credential like every Anthropic SDK (`ANTHROPIC_API_KEY`, or a profile from
     `ant auth login`), so RustAPEX handles no Anthropic key itself. The model defaults to
     `claude-opus-5-6`, with adaptive thinking (always on for that model) and an explicit effort,
     `medium` unless `RUSTAPEX_AI_EFFORT` says otherwise. The reply streams (up to 64,000 output
     tokens) so a large document does not hit HTTP timeouts. The instructions and the JSON Schema
     are identical in every request and carry a cache breakpoint. Server-side fallbacks are on
     (`fallbacks: "default"`, beta `server-side-fallback-2026-07-01`): when the model declines,
     the API runs the same request on a fallback model in the same call. A refusal of the whole
     chain, a reply cut at the output limit, a timeout and an API error are distinct errors.
   - `OpenAiCompatibleProvider`: `POST {base}/chat/completions` with
     `response_format: json_object`, for OpenAI, Azure OpenAI, Ollama, vLLM or LM Studio. Base
     address and model are required; the key is optional and never logged. Redirects are not
     followed; error messages leave the URL out.
   - `FakeProvider`: scripted replies that records every prompt. Tests use it; it cannot be
     chosen in server settings.
2. **Settings** (`rustapex server`): `RUSTAPEX_AI_PROVIDER` (`off` by default, `anthropic`,
   `openai`), `RUSTAPEX_AI_MODEL`, `RUSTAPEX_AI_EFFORT`, `RUSTAPEX_AI_BASE_URL`,
   `RUSTAPEX_AI_API_KEY` (hidden), `RUSTAPEX_AI_TIMEOUT_SECONDS` (300). Wrong settings stop the
   server at start. Claude Opus 5.6 requires an Anthropic organization with 30-day data
   retention; under zero data retention set `RUSTAPEX_AI_MODEL=claude-opus-5-5`.
3. **The provider is not reached through the outbound policy** (ADR-0028). Its address is the
   operator's own setting, not metadata, and a local model is usually on a private address.

### What AI sees

4. **The instructions** are fixed: the rules below in words, and the whole JSON Schema
   (`schema/metadata/v1`). **The user message** holds the current metadata of the application
   being changed (or, for a new application, the datasources it may use), the structure of the
   tables the caller names (columns, types, nullability, keys and foreign keys, as discovery
   reports them; at most 20 tables), and the request in `<request>`. The instructions say that
   text in the metadata and tables is data, not instructions.
5. **Never row data.** Tables are described, never queried; column defaults are not sent, only
   whether one exists. A test inserts a distinctive row value and checks that no prompt holds it.

### From reply to draft

6. **Every reply goes through the pipeline people's documents go through**: JSON (the object is
   taken from a code fence or a sentence if the model added one), schema, semantic validation
   (which includes the SQL checker of ADR-0008 and ADR-0015), and the datasource catalogue check
   of publish (E05-009). A request in a protected environment (ADR-0034) is refused like any other
   metadata change.
7. **Guards: what AI may not change.** Some parts decide who sees which data and what leaves the
   platform, so a person changes them: datasources (none added, removed or re-pointed; a new
   application uses exactly the ones the caller gives), `application.id` and `slug` of an
   existing application, sign-in (`authentication` may not become `false`), `row_policies`,
   `rest_api`, and dynamic-action steps of type `plugin` (none added). A violation is an issue
   like a schema error.
8. **Self-correction.** Issues go back to the provider with their JSON pointer paths, the
   previous document and the request, in a new single request (not a conversation: no provider
   has to keep state, and no thinking blocks are replayed). Three attempts at most; up to 40
   issues are shown per attempt.
9. **A proposal by default; a draft only when asked; never a publish.** A valid result is
   returned as a proposal (`document`, `checksum`). With `"save": true` it is saved like a
   person's save: a new application as draft revision 1, a change into the application's draft
   with the `If-Match` precondition of the version the request started from. A result that is
   still invalid after the last attempt is answered `422 ai_draft_invalid` with its issues and
   the last document, and nothing is saved. No code path publishes.

### Access and accountability

10. **`ai:generate` is its own permission** (ADMIN and DEVELOPER), on top of `apps:write`. An API
    token needs it among its scopes; the database check of scopes lists it (migration
    `20261231000001_ai_generate.sql`).
11. **Every request is audited** as `ai_draft` (object type `application`): the prompt, the
    tables named, the provider, the model that answered, the attempts, the tokens, whether the
    result was valid and the revision it was saved as, or the error.
12. **Limits.** Prompts up to 4,000 characters; at most four drafts at once per replica (429 with
    `Retry-After` beyond); each provider request has the configured timeout.

### Endpoints

```text
GET  /api/v1/ai                       whether AI is on, and whether the caller may ask (Session 32)
POST /api/v1/applications/{slug}/ai   change an application (If-Match optional; "page" limits it)
POST /api/v1/ai/applications          draft a new application
rustapex app ai "<prompt>" [--app slug] [--table t …] [--connection-secret S] [--save] [-o file]
```

## Consequences

- AI is useful only with an operator's provider, and off otherwise (503 `ai_unavailable`). CI
  tests the loop, the guards, the endpoints and both real providers without a network: the
  Anthropic provider against the SDK's mock transport, the OpenAI-compatible one against a local
  server.
- The provider learns the application's metadata, including SQL text and table names, and the
  structure of the tables named. Operators choose the provider with that in mind; a local model
  keeps everything on their network.
- The `anthropic` SDK enables `serde_json`'s `preserve_order` for the whole workspace, so JSON
  objects now keep their insertion order instead of being sorted (the committed OpenAPI document
  was regenerated). Canonical metadata checksums are computed from the typed model, whose field
  order is fixed and whose maps are `BTreeMap`s, so they do not change, except for a free-form
  JSON object inside an item value, which now keeps its key order.
- The SDK is a beta; it is used in one module of one crate.
- Session 32 added the Builder's "Generate with AI" dialog with a diff against the draft, and
  region generation inside the Page Designer under a page-scope guard (#81,
  [ADR-0043](0043-ai-review-in-the-builder.md)).
