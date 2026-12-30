# ADR-0035: Releases from a maintainer's tag, signed keylessly, and a Helm chart without a database

- Status: Accepted
- Date: 2026-12-29

## Context

Phase 4 (Developer Ecosystem, 0.5.0) needs published artifacts: E01-007 (#62) asks for GHCR
images of the server and web app (multi-arch), CLI binaries for Linux, macOS and Windows and
changelog-driven GitHub releases; E01-008 (#63) for CycloneDX SBOMs of the Rust and npm
dependencies, signed images and provenance; E01-011 (#72) for a Kubernetes deployment, as a Helm
chart with probes, secrets and a migration job, proven by an installation on kind in CI. Tags
v0.2.0 to v0.4.0 were made by hand and published nothing. Deployment packages (ADR-0033) are not
signed yet; that remains for later.

## Decision

1. **A maintainer's tag is the only trigger.** `.github/workflows/release.yml` publishes when a
   tag `v<semver>` is pushed; nothing else creates tags. The tag may come from Git or from
   publishing a release on GitHub; the workflow creates the release, or attaches the files to
   the one that exists and keeps the maintainer's text (`scripts/release/publish.sh`). Before building it checks
   that the tag, the workspace version in `Cargo.toml` and the chart's `version`/`appVersion` are
   equal and that `CHANGELOG.md` has a `## [<version>]` section, which becomes the release notes
   (`scripts/release/prepare.sh`). A version with a suffix (`0.5.0-rc.1`) is a pre-release and
   does not move `latest`.
2. **Dry run on every change to the release machinery.** Pull requests touching the workflow,
   the release scripts, the Dockerfiles or the chart run the same builds without credentials:
   images are built but not pushed, nothing is signed, and the assembled files (binaries,
   SBOMs, chart, `SHA256SUMS`) are kept as the `release-dry-run` workflow artifact.
3. **Native builds, no emulation.** Each architecture is built on its own runner (Linux x86_64
   and arm64, macOS arm64 also building x86_64, Windows x86_64); images are pushed by digest per
   architecture and joined into one multi-arch tag (`<version>`, `<major.minor>`, `latest`).
   Linux binaries are built on the oldest supported Ubuntu so they run on older glibc. TLS is
   rustls everywhere, so no OpenSSL is needed on any platform.
4. **Keyless signing and provenance through GitHub's OIDC identity.** Images are signed with
   cosign against Sigstore (Fulcio certificate bound to this repository's release workflow,
   entry in the Rekor log) and get a GitHub build provenance attestation; BuildKit adds an SBOM
   and provenance to every architecture's image. Release files are covered by `SHA256SUMS`,
   which is signed with `cosign sign-blob` (bundle `SHA256SUMS.sigstore.json`) and attested. No
   signing key or secret exists to leak or rotate; the workflow token is enough.
5. **SBOMs are release assets.** CycloneDX 1.6 JSON: one for the `rustapex` binary (all Rust
   crates, build dependencies excluded, from `cargo cyclonedx`) and one for the web app's
   production npm dependencies (`@cyclonedx/cyclonedx-npm`).
6. **The Helm chart runs RustAPEX, not PostgreSQL.** `deploy/helm/rustapex` deploys the server
   and (optionally) the web app with liveness/readiness on `/health` and `/ready`, restricted
   security contexts (non-root, read-only root file system for the server, no service account
   token), the database URL from an existing Secret (or one the chart makes), bootstrap and
   datasource secrets from existing Secrets, `environment`/`deployApproval` (ADR-0034) and an
   optional Ingress. Platform migrations run once per install or upgrade in a
   `pre-install,pre-upgrade` Job (`rustapex db migrate`); the server starts without
   `--migrate`, so replicas never race. `helm test` runs `rustapex doctor` against the service.
   The database is the operator's: a managed service or an operator such as CloudNativePG,
   because backups, failover and upgrades of PostgreSQL do not belong in an application chart.
   The chart is published as an OCI artifact on GHCR and as a release asset; its version follows
   the RustAPEX version.
7. **CI installs the chart on kind** with the images the compose job just built: install,
   `helm test`, sign in as the bootstrap user, check the environment, upgrade to two replicas
   (the migration job runs again) and test again. The chart refuses to render without a database
   and with an unknown approval mode.

## Consequences

- Publishing needs nothing from the maintainer but the tag, once the repository allows the
  workflow to write packages and the GHCR packages are made public (see `docs/RELEASING.md`).
- Anyone can verify an image or a download with `cosign verify` / `cosign verify-blob` and
  `gh attestation verify`, against this repository's identity rather than a key.
- A release takes the slowest native build (about the Windows or macOS CLI build); dry runs on
  pull requests cost runner time only when the release machinery changes.
- The chart has no database dependency to keep up to date; installations must provide one.
- Signing deployment packages (ADR-0033) and publishing to crates.io or Homebrew stay open.
