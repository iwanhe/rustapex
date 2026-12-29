# ADR-0034: One server per environment, promotion of the same package, approval on the server

- Status: Accepted
- Date: 2026-12-29

## Context

Phase 4 acceptance: an application deploys from Git, CI validates metadata, QA and production
support versioned deployment, rollback works (ROADMAP). E10-007 (#67) asks for an environment
registry, promotion records and an approval gate for production; E10-009 (#68) for a reusable
Git workflow and a sample repository that deploys from Git. Deployment packages and their
history exist since ADR-0033. Decisions taken when planning Phase 4 (Dec 29, 2026): one server
and platform database per environment; the same package is deployed to each; a deployment to
production waits until another user with the approval right approves it, enforced by the server;
GitHub Environments are an extra layer in the workflow template.

## Decision

1. **A server knows which environment it is.** `RUSTAPEX_ENVIRONMENT` names it (default
   `development`), `RUSTAPEX_DEPLOY_APPROVAL` (`none` | `required`) says whether changes need
   approval; `GET /api/v1/environment` reports both. Every deployment records the environment.
   There is no central registry of environments: each environment is its own server, and the
   list of servers lives where deployments start (the Git workflow's variables), which keeps
   production free of any link to less trusted environments.
2. **Promotion moves the same package.** Deployments keep the package they carried
   (`application_deployments.package`); `GET /api/v1/deployments/{id}/package` returns it as sent.
   `rustapex app promote <slug> --from <server>` finds the successful package deployment whose
   result is live there, verifies the package and its recorded digest, and deploys it with
   `promoted_from` (source environment and deployment), which the target records.
3. **Approval is enforced by the server, not by the client.** Where approval is required, a
   deployment or rollback request is stored as `pending` and runs nothing (202); one may wait per
   application (partial unique index). `POST /api/v1/deployments/{id}/approve` needs the new
   permission `deployments:approve` (ADMIN) and a different user than the requester (compared by
   user id), claims the request atomically, verifies the stored package again and runs it under
   the deployment lock; `reject` is open to approvers and to the requester (withdraw). Decisions
   carry an optional comment and are audited (`deploy_requested`, `deploy_approved`,
   `deploy_rejected`, then `deploy` or `deploy_failed`).
4. **A protected environment changes only through deployments.** With approval required,
   creating, saving, generating, publishing and archiving applications are refused (409
   `protected_environment`), and `POST /applications/{slug}/rollback` becomes a pending rollback
   deployment (metadata only, ADR-0033). Role assignment, user attributes and webhooks stay
   direct: they are operations, not application versions.
5. **The Git workflow is a reusable GitHub Actions workflow** in this repository
   (`.github/workflows/rustapex-app.yml`): validate, `migrate --check`, package (artifact), then
   deploy or promote with a token from secrets, optionally inside a GitHub Environment (reviewers,
   branch rules). The CLI is installed from a Git revision until release binaries exist (E01-007).
   `rustapex init` writes a caller; `examples/git-deploy` is the sample repository, and CI runs it
   end to end against a development and an approval-protected production server.

## Consequences

- The acceptance criteria of Phase 4 are covered in CI by `tests/deploy/git-deploy.sh`.
- Emergency rollback in production also needs a second person. That is the intent; a team with
  one administrator cannot use `required` and should rely on GitHub Environment reviewers.
- Packages are stored per deployment (at most 2 MiB each); history grows with deployments.
- Approver tokens need `apps:write` next to `deployments:approve`, because every state-changing
  platform route is behind `apps:write`.
- A pending request does not expire; it stays until approved, rejected or withdrawn.
