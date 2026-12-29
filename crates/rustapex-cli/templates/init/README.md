# {{name}}

A [RustAPEX](https://github.com/iwanhe/rustapex) application. Everything the runtime shows is
defined in [`app.yaml`](app.yaml); this repository holds the metadata, not application code.

## Run it locally

```bash
cp .env.example .env     # fill in POSTGRES_PASSWORD, the bootstrap password and API token
docker compose up -d --wait
docker compose run --rm seed            # imports and publishes app.yaml
```

Sign in at <http://localhost:3000/login> with the bootstrap user, then give yourself the
application role and open the app:

```bash
token=$(docker compose run --rm -T server token create admin --name local \
  --scope apps:read --scope apps:write --scope roles:manage --expires-days 1)
docker compose run --rm -e RUSTAPEX_TOKEN="$token" seed app assign {{slug}} APP_USER admin
```

Open <http://localhost:3000/apps/{{slug}}>.

## Change it

1. Edit `app.yaml` (`rustapex schema > application.schema.json` gives your editor completion).
2. `rustapex app validate app.yaml`
3. `docker compose run --rm seed` (or `rustapex app import app.yaml --publish`)

Every publish is a new revision; `rustapex app rollback {{slug}} --revision N` makes an older one
live again.

## CI

Tables behind the application go in `migrations/` (see its README), reference rows in `seed/`.
`rustapex app package .` bundles them with `app.yaml` into `dist/{{slug}}-<version>.rpx.json`.

## CI and environments

`.github/workflows/rustapex.yml` calls RustAPEX's reusable workflow: every push and pull request
validates and packages the application; a push to `main` deploys it to QA; running the workflow
by hand with *promote* deploys the package live in QA to production. Set the variables
`RUSTAPEX_QA_URL` and `RUSTAPEX_PROD_URL` and the secrets `RUSTAPEX_QA_TOKEN` and
`RUSTAPEX_PROD_TOKEN` (personal API tokens with `apps:read`, `apps:write` and `apps:deploy`).
A production server started with `RUSTAPEX_DEPLOY_APPROVAL=required` holds the deployment until
another user runs `rustapex app approve <id>`.
