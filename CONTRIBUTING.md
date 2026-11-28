# Contributing to the RentnerProxy app SDK

The SDK is the public contract between RentnerProxy apps and their platform, with a TypeScript package and Rust crates built from it. Contributions should describe the behavior that exists or is being proposed.

## Before starting

Search [existing issues](https://github.com/RentnerProxy/app-sdk/issues) and discuss substantial contract changes before implementing them. Use the bug or feature form for a concrete problem; general questions can use a blank issue. Repository discussions are not enabled.

Write repository contributions in English, including issues, pull requests, reviews, commit messages, and documentation. Participation follows [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md). Report vulnerabilities as described in [SECURITY.md](SECURITY.md), never in a public issue.

The maintainer and code owner is [@RentnerKev](https://github.com/RentnerKev). Keep changes focused, branch from `main`, and open a pull request. Use Conventional Commit titles such as `fix(contracts): reject an empty capability list` or `docs: clarify the release steps`.

## Development setup

Use Bun 1.4.5 and the Rust toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml). Run commands from the repository root:

```bash
bun install --frozen-lockfile
bun run contracts:check
```

Use only synthetic documents and fixtures. Never commit credentials, environment files, tokens or production data.

## Code and generated files

The contract sources live in `contracts/v1`, the Rust crates in `core/`, and the npm package manifest in `packages/app-contracts`. Follow neighboring modules and the checked-in TypeScript, Oxlint, Bun formatter, rustfmt, and Clippy configuration.

Do not edit generated files by hand: `contracts/v1/contracts.schema.json`, `contracts/v1/openapi.json`, `contracts/v1/http-operations.generated.ts`, `core/app-contracts/src/http/operations.rs`, and the copies in `core/app-contracts` and the crate `LICENSE` files. Change the sources (`contracts/v1/*.ts` or `http-operations.json`) and run `bun run contracts:generate`. `bun run contracts:check` fails when they differ.

The contract is versioned. Within v1, only additive changes are allowed: they must keep every valid existing document valid, and need fixtures that cover the new behavior in `contracts/v1/*fixtures.json` plus tests in TypeScript and Rust. A breaking change needs a new major version and is discussed in an issue first.

Keep TypeScript tests under `tests` and Rust tests next to the crate they cover.

## Verification

Run checks appropriate to the change and report their results and any limitations in the pull request:

```bash
bun run contracts:check
bun run typecheck
bun run lint
bun run test
bun run core:format:check
bun run core:lint
bun run core:test
bun run package:build <output> <commit>   # needs a clean checkout of the commit
```

The Autofix workflow handles covered formatting; format files under `.github/` yourself with `bun --no-env-file fmt`, because autofix.ci does not change that folder. Address remaining diagnostics and avoid unrelated rewrites.

Add meaningful tests for behavior, invalid input, and relevant failure paths. Explain when a change does not need an automated test.

## Pull requests

Complete the pull request template. Describe the problem, resulting behavior, verification, and compatibility implications. Link a relevant issue with `Fixes #123` or explain why no issue is needed. Wait for required CI and review feedback.

## Releasing

A release publishes the four Rust crates to crates.io (`rentnerproxy-artifacts`, `rentnerproxy-app-contracts`, `rentnerproxy-app-catalog`, `rentnerproxy-app-pipeline`), the npm package `@rentnerproxy/app-contracts`, and a GitHub release with the packaged artifacts. Only the maintainer releases. A contribution or a successful CI run does not authorize publishing, creating credentials, or changing repository settings.

1. Choose the next version. It is the contract version: patch for fixes, minor for additive changes, major for breaking changes.
2. In one pull request, set the version in `core/Cargo.toml` (`[workspace.package]` and both `[workspace.dependencies]` entries), `packages/app-contracts/package.json` and `contractVersion` in `contracts/v1/primitives.ts`, run `bun run contracts:generate` and update `core/Cargo.lock`. `bun run release:check` verifies that everything matches.
3. After the pull request is merged, tag the merge commit on `main` and push the tag:

    ```bash
    git tag v1.1.0
    git push origin v1.1.0
    ```

4. [release.yml](.github/workflows/release.yml) verifies that the tag equals the versions and that its commit is on `main`, runs the full checks, builds and smoke-tests the packages, then publishes the crates in dependency order, the npm package and the GitHub release. The publishing jobs run in the GitHub environment `release`. Every publishing step skips a version that already exists, so a failed run can be rerun.

### One-time setup for the first release

crates.io requires the first version of a crate to be published with an API token, and npm needs the package to exist before a trusted publisher can be configured for it. Do this once:

1. Create the GitHub environment `release` (Settings, Environments). Restrict its deployment to tags matching `v*.*.*` and add a required reviewer if wanted.
2. Create a crates.io API token with the scopes `publish-new` and `publish-update`, and an npm granular access token that may publish `@rentnerproxy/app-contracts` and bypasses 2FA. Store them as the environment secrets `CARGO_REGISTRY_TOKEN` and `NPM_TOKEN`.
3. Push the first tag. The jobs use the secrets because they are set, publish all packages and attach the artifacts to the release.
4. Configure trusted publishing for each package, as described below.
5. Delete the environment secrets `CARGO_REGISTRY_TOKEN` and `NPM_TOKEN` and revoke both tokens. From now on the release workflow publishes with trusted publishing only; the workflow switches automatically when a secret is not set.

Trusted publisher settings (repository owner `RentnerProxy`, repository `app-sdk`, workflow `release.yml`, environment `release`):

- crates.io: on each of the four crates, Settings, Trusted Publishing, Add (GitHub).
- npm: on `@rentnerproxy/app-contracts`, Settings, Trusted Publisher, GitHub Actions. The repository URL in `packages/app-contracts/package.json` must stay exactly `git+https://github.com/RentnerProxy/app-sdk.git`.

The workflow grants `id-token: write` only to the two publishing jobs. npm trusted publishing needs npm 11.5.1 or later and Node 22.14 or later; the workflow uses Node 24.
