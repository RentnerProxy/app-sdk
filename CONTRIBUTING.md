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

A release publishes the five Rust crates to crates.io (`rentnerproxy-artifacts`, `rentnerproxy-app-contracts`, `rentnerproxy-app-catalog`, `rentnerproxy-app-pipeline`, `rentnerproxy-app-runtime`), the npm packages `@rentnerproxy/app-contracts` and `@rentnerproxy/app-ui`, and a GitHub release with the packaged artifacts. Only the maintainer releases. A contribution or a successful CI run does not authorize publishing, creating credentials, or changing repository settings.

1. Choose the next version. It is the contract version: patch for fixes, minor for additive changes, major for breaking changes.
2. In one pull request, set the version in `core/Cargo.toml` (`[workspace.package]` and both `[workspace.dependencies]` entries), `packages/app-contracts/package.json`, `packages/app-ui/package.json` (its version and its `@rentnerproxy/app-contracts` dependency) and `contractVersion` in `contracts/v1/primitives.ts`, run `bun run contracts:generate` and update `core/Cargo.lock`. `bun run release:check` verifies that everything matches.
3. After the pull request is merged, tag the merge commit on `main` and push the tag:

    ```bash
    git tag v1.1.0
    git push origin v1.1.0
    ```

4. [release.yml](.github/workflows/release.yml) runs without a manual step. It verifies that the tag equals the versions and that its commit is on `main`, and creates the GitHub release with a building banner. Then it runs the full checks, builds and smoke-tests the packages, and publishes the crates in dependency order and the npm packages, the contract before the UI package. Finally it attaches the packages and replaces the banner with the release notes: the packages, the merged pull requests by category, the contributors and the comparison with the previous release.
5. If a step fails, the release shows a failure banner. Every publishing step skips a version that already exists, so rerunning the failed jobs completes the release. A crate version is skipped only when crates.io records the tagged commit as its source and its files equal the package of that commit; otherwise the release fails, because a published version cannot be replaced.

The repository rulesets let only the maintainer create or change release tags. The publishing jobs run in the GitHub environment `release`, which only allows tags matching `v*.*.*`. The status banners live in [.github/assets/release-banners](.github/assets/release-banners).

### Trusted publishing

All packages are published only through trusted publishing; no registry tokens are stored or accepted. Trusted publisher settings (repository owner `RentnerProxy`, repository `app-sdk`, workflow `release.yml`, environment `release`):

- crates.io: on each of the five crates, Settings, Trusted Publishing, Add (GitHub).
- A new crate: crates.io offers trusted publishing only for a crate that exists. A new crate builds against the versions of the other crates already on crates.io, so before the next release the maintainer:
    1. publishes it once by hand, with their own short-lived token scoped to that crate, from a clean checkout of the `main` commit that added it: first `cargo publish --manifest-path core/Cargo.toml --locked --package <crate> --dry-run`, then the same command without `--dry-run`;
    2. adds the trusted publisher to that crate and deletes the token.

    The next release publishes the crate's next version through trusted publishing like the others. A release that reaches a crate without a trusted publisher stops at "Publish crates"; publishing that version by hand from a clean checkout of the tag and rerunning the failed jobs completes it.

- npm: on `@rentnerproxy/app-contracts` and `@rentnerproxy/app-ui`, Settings, Trusted Publisher, GitHub Actions. The repository URL in both `package.json` files must stay exactly `git+https://github.com/RentnerProxy/app-sdk.git`.
- A new npm package: npm, too, offers trusted publishing only for a package that exists. The release that first contains it stops at "Publish npm package" after the packages that already have a trusted publisher. The maintainer then:
    1. publishes that version once by hand from the release's verified tarball (the `sdk-release` artifact, or `bun run package:build` on a clean checkout of the tag) with `npm publish <tarball> --access public`, adding `--tag next` for a prerelease such as `1.8.0-rc.1` as the workflow does, signed in with their own account;
    2. adds the trusted publisher to the new package. Rerunning the failed jobs then completes the release, because the publishing step skips versions that exist.

The workflow grants `id-token: write` only to the two publishing jobs. npm trusted publishing needs npm 11.5.1 or later and Node 22.14 or later; the workflow uses Node 24.
