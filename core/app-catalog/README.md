# rentnerproxy-app-catalog

Verify and update signed RentnerProxy app catalogs. The crate implements the TUF-style trust chain (root, targets,
snapshot and timestamp roles) around the catalog document defined by `rentnerproxy-app-contracts`:

- `read_catalog` and `read_package_catalog` verify a catalog against a pinned root, including rotation and expiry,
- `update_catalog` and `bootstrap_catalog` sign and publish new catalog generations.

The crate is part of the [RentnerProxy app SDK](https://github.com/RentnerProxy/app-sdk) and uses the same version as
the other SDK crates.

```toml
[dependencies]
rentnerproxy-app-catalog = "1"
```

Licensed under the MIT license.
