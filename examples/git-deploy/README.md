# Release Notes — deployed from Git

A sample application repository for the Git-based workflow (E10-009,
[ADR-0034](../../docs/adr/0034-environments-and-approved-deployments.md)):

```text
app.yaml                              metadata (validated and packaged on every push)
migrations/0001_create_release_notes.sql   data model, forward only
seed/0001_first_notes.sql             rows every environment starts with
.github/workflows/rustapex.yml        build → QA on main → promote to production on request
```

The flow, by hand:

```bash
rustapex app validate app.yaml && rustapex app migrate --check app.yaml
rustapex app package .                                   # dist/release-notes-1.0.0.rpx.json
RUSTAPEX_URL=$QA RUSTAPEX_TOKEN=$QA_TOKEN rustapex app deploy dist/release-notes-1.0.0.rpx.json
RUSTAPEX_URL=$PROD RUSTAPEX_TOKEN=$PROD_TOKEN \
  rustapex app promote release-notes --from $QA --from-token $QA_TOKEN   # waits for approval
RUSTAPEX_URL=$PROD RUSTAPEX_TOKEN=$APPROVER_TOKEN rustapex app approve <deployment id>
RUSTAPEX_URL=$PROD RUSTAPEX_TOKEN=$PROD_TOKEN rustapex app rollback release-notes --revision 1
```

The CI of this repository runs exactly this against a development and a production server
(`tests/deploy/git-deploy.sh`). To release a new version, raise `application.version`, add
`migrations/0002_….sql` if the data model changes, and push.
