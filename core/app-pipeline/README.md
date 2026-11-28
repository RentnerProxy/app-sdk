# rentnerproxy-app-pipeline

Library operations behind RentnerProxy app releases:

- `package::execute` validates, ABI-checks, compresses and promotes an app package (`validate-package`,
  `verify-package-abi`, `compress-package`, `promote-package` and related operations),
- `source`, `dependency`, `sbom`, `evidence`, `sandbox` and `publication` build and check the review evidence,
- `smoke` bootstraps each candidate with the protocol versions negotiated from its manifest (the `version` input is deprecated and ignored) and runs the runtime smoke probe. Disable the default `pipeline` feature to build only this
  small module, for example for a static probe binary.

The operations take and return JSON documents, so a host can expose them through a thin command-line wrapper. The
crate is part of the [RentnerProxy app SDK](https://github.com/RentnerProxy/app-sdk) and uses the same version as the
other SDK crates.

```toml
[dependencies]
rentnerproxy-app-pipeline = "1"
```

Licensed under the MIT license.
