# RentnerProxy app SDK

[![CI](https://github.com/RentnerProxy/app-sdk/actions/workflows/ci.yml/badge.svg)](.github/workflows/ci.yml)
[![MIT License](https://img.shields.io/badge/License-MIT-22C55E?style=flat-square)](LICENSE)

The app SDK defines the contract that a RentnerProxy app and its platform must fulfil: the app manifest, release and
catalog documents, the platform API, the app protocol, the UI bridge and the HTTP surface over `app.sock` and
`core.sock`. It ships as one versioned contract with matching implementations:

- `contracts/v1` holds the TypeScript sources, the generated JSON Schema and OpenAPI documents and the shared
  fixtures.
- `core/` holds the Rust crates that validate and process the contract.
- `packages/app-contracts` builds the TypeScript package.

## Packages

| Package                                                 | Install                                   | Purpose                                                                            |
| ------------------------------------------------------- | ----------------------------------------- | ---------------------------------------------------------------------------------- |
| [`@rentnerproxy/app-contracts`](packages/app-contracts) | `npm install @rentnerproxy/app-contracts` | Zod schemas, validators, typed HTTP descriptors, JSON Schema, OpenAPI and fixtures |
| [`rentnerproxy-app-contracts`](core/app-contracts)      | `cargo add rentnerproxy-app-contracts`    | Offline validators and typed HTTP and protocol descriptors                         |
| [`rentnerproxy-app-catalog`](core/app-catalog)          | `cargo add rentnerproxy-app-catalog`      | Verify and update signed app catalogs                                              |
| [`rentnerproxy-app-pipeline`](core/app-pipeline)        | `cargo add rentnerproxy-app-pipeline`     | Package, evidence and smoke-probe operations                                       |
| [`rentnerproxy-artifacts`](core/artifacts)              | `cargo add rentnerproxy-artifacts`        | Bounded JSON, file and stream helpers                                              |
| [`rentnerproxy-app-runtime`](core/app-runtime)          | `cargo add rentnerproxy-app-runtime`      | Write app backends in Rust: bootstrap, platform API client and `app.sock` server   |

`core/tooling` is the unpublished generator and packaging tool behind `bun run contracts:generate`.

## Versioning

The contract has one version, and every package and crate carries it: `@rentnerproxy/app-contracts`, the five crates
and `contractVersion` in `contracts/v1/primitives.ts` always match, and a release tag is `v<version>`.

- The contract follows SemVer. Within v1, changes are additive: new optional fields, operations and fixtures that
  existing apps and platforms keep working with. Tighter validation of accepted documents is a breaking change.
- A breaking change needs a new major version and a new `contracts/v<major>` source tree. v1 stays available.
- Patch releases fix defects without changing what a valid document is.

## Development

Use Bun 1.4.5 and the Rust toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml).

```bash
bun install --frozen-lockfile
bun run contracts:check   # generated documents and crate copies are up to date
bun run typecheck
bun run lint
bun run test              # TypeScript tests
bun run core:format:check
bun run core:lint
bun run core:test
```

After changing `contracts/v1`, run `bun run contracts:generate` and commit the regenerated files. They include
`contracts.schema.json`, `openapi.json`, `http-operations.generated.ts`, `core/app-contracts/src/http/operations.rs`
and the copies that the packaged `rentnerproxy-app-contracts` crate needs, because a published crate cannot read files
outside its own directory.

`bun run package:build <output> <commit>` builds the npm tarball and the `.crate` files exactly as a release does,
verifies that the build is reproducible and smoke-tests the packages as a consumer would use them. It needs a clean
checkout of the given commit.

## Releasing

Releases are published by [release.yml](.github/workflows/release.yml) without a manual step when a tag `vX.Y.Z` is
pushed. The workflow, its status banners and its trusted publishing setup are described in
[CONTRIBUTING.md](CONTRIBUTING.md#releasing).

## Contributing and security

Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request and follow the
[code of conduct](CODE_OF_CONDUCT.md). Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md).

Licensed under the [MIT license](LICENSE).
