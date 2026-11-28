# rentnerproxy-app-contracts

The versioned RentnerProxy app contract for Rust: offline validators for app manifests, releases, candidates and
catalogs, plus the typed HTTP and protocol descriptors an app and its platform exchange over `app.sock` and
`core.sock`.

The JSON Schema and OpenAPI documents are generated from the TypeScript sources of the
[RentnerProxy app SDK](https://github.com/RentnerProxy/app-sdk) and bundled into this crate. The crate version is the
contract version: additive changes bump the minor version, breaking changes need a new major version.

```toml
[dependencies]
rentnerproxy-app-contracts = "1"
```

```rust
use rentnerproxy_app_contracts::Contracts;

let contracts = Contracts::new()?;
contracts.validate_manifest(&manifest)?;
```

`UPSTREAM_PROBE_FIXTURES` exposes shared fixture cases so platforms and apps classify upstream probe results the same
way.

Licensed under the MIT license.
