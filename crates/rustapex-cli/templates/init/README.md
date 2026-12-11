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

`.github/workflows/rustapex.yml` validates `app.yaml` on every push and pull request. Its manual
`deploy` job imports and publishes to the server in the `RUSTAPEX_URL` variable with the
`RUSTAPEX_TOKEN` secret (a personal API token with `apps:read` and `apps:write`).
