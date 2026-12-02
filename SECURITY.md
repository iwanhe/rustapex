# Security Policy

## Supported versions

RustAPEX is pre-release (`0.x`). Security fixes are made on `main` only.

## Reporting a vulnerability

**Please do not open a public issue for security problems.**

Report privately through GitHub: **Security → Report a vulnerability** on this repository
(private vulnerability reporting). Include:

- affected component and version/commit,
- steps to reproduce or a proof of concept,
- impact as you understand it.

You will get an acknowledgement within 5 working days. We coordinate a fix and a disclosure date
with you, and credit you in the release notes unless you prefer otherwise.

## Scope

In scope: the Rust server and CLI, the web app, the metadata format and its validation, migrations,
container images and deployment manifests in this repository.

The platform's threat model, controls and the release security gate are documented in
[`docs/SECURITY.md`](docs/SECURITY.md).
