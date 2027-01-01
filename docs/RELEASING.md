# Releasing

RustAPEX releases are published by `.github/workflows/release.yml` when a maintainer pushes a
version tag or publishes a release with a new version tag on GitHub
([ADR-0035](adr/0035-release-pipeline-and-helm-chart.md)). The workflow never creates tags.

## What a release contains

| Artifact | Where |
|---|---|
| Server image (multi-arch: amd64, arm64) | `ghcr.io/iwanhe/rustapex-server:<version>` (also `<major.minor>`, `latest`) |
| Web app image (multi-arch) | `ghcr.io/iwanhe/rustapex-web:<version>` |
| Helm chart | `oci://ghcr.io/iwanhe/charts/rustapex` and `rustapex-<version>.tgz` on the release |
| CLI binaries | `rustapex-<version>-<target>.tar.gz` / `.zip` for x86_64 and aarch64 Linux, x86_64 and aarch64 macOS, x86_64 Windows |
| SBOMs (CycloneDX 1.6) | `rustapex-<version>.cdx.json` (Rust), `rustapex-web-<version>.cdx.json` (npm) |
| Checksums | `SHA256SUMS` and its Sigstore bundle `SHA256SUMS.sigstore.json` |

Images carry a cosign signature, a GitHub build provenance attestation and BuildKit SBOM and
provenance attestations. The release notes are the version's section of `CHANGELOG.md`, unless
the maintainer wrote their own on GitHub.

## One-time repository setup

1. **Settings → Actions → General → Workflow permissions:** either setting works, because the
   release workflow asks for `contents`, `packages`, `id-token` and `attestations` write itself;
   if the organisation restricts workflows to read-only tokens, allow them to be raised.
2. **First release only:** after the workflow has pushed the first images and the chart, open
   each package on GitHub (`rustapex-server`, `rustapex-web`, `charts/rustapex`), choose
   *Package settings → Change visibility → Public*, and connect it to this repository. New
   packages are private until then, and `helm install` / `docker pull` need a login.
3. No secrets are needed: signing is keyless (GitHub OIDC → Sigstore) and pushes use the
   workflow's own token.

## Cutting a release

1. Open a pull request that sets the version everywhere and closes the changelog:
   - `Cargo.toml` `[workspace.package] version`
   - `deploy/helm/rustapex/Chart.yaml` `version` and `appVersion`
   - `CHANGELOG.md`: rename `## [Unreleased]` to `## [<version>] — <date> — <name>` and add a new
     empty `## [Unreleased]` above it
   The release dry run on that pull request checks that these agree.
2. Merge it and wait for CI on `main`, then tag the merge commit, either way:

   **On GitHub.** *Releases → Draft a new release*, type the new tag (`v0.5.0`), choose *Create
   new tag on publish*, target `main`, and publish. The workflow attaches the files to that
   release when the builds are done. It keeps your title and text; an empty description gets the
   CHANGELOG section. Leave GitHub's *release immutability* setting off for this way: it refuses
   files added after publishing.

   **With Git.** The workflow creates the release:
   ```bash
   git switch main && git pull
   git tag -a v0.5.0 -m "RustAPEX 0.5.0"
   git push origin v0.5.0
   ```
3. Watch *Actions → Release*. A mismatch between the tag and the files stops the run before
   anything is built; delete the release if you made one and the tag
   (`git push origin :refs/tags/v0.5.0`), fix, tag again.

   When a build fails or GitHub cancels it (for example, no macOS runner was free), nothing is
   published; a release you published on GitHub stays without files. Keep the release and the
   tag, and choose *Re-run jobs → Re-run failed jobs* within 7 days, while the results of the
   other builds are kept.

A tag with a suffix (`v0.5.0-rc.1`) makes a pre-release; it does not move `latest` or
`<major.minor>`.

## Verifying downloads and images

```bash
# Files: checksum, then the signature over the checksums.
sha256sum --ignore-missing -c SHA256SUMS
cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json \
  --certificate-identity-regexp '^https://github.com/iwanhe/rustapex/.github/workflows/release.yml@refs/tags/v' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
gh attestation verify rustapex-0.5.0-x86_64-unknown-linux-gnu.tar.gz --repo iwanhe/rustapex

# Images.
cosign verify ghcr.io/iwanhe/rustapex-server:0.5.0 \
  --certificate-identity-regexp '^https://github.com/iwanhe/rustapex/.github/workflows/release.yml@refs/tags/v' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
gh attestation verify oci://ghcr.io/iwanhe/rustapex-server:0.5.0 --repo iwanhe/rustapex
```
