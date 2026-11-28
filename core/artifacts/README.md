# rentnerproxy-artifacts

Bounded JSON, file and stream helpers that the RentnerProxy app crates share:

- strict JSON parsing that rejects duplicate members and enforces wire limits,
- regular-file reads and SHA-256 file identities that refuse links and oversized input,
- streaming verification of a downloaded artifact against its expected size and digest.

The crate is part of the [RentnerProxy app SDK](https://github.com/RentnerProxy/app-sdk). It versions together with
`rentnerproxy-app-contracts`, `rentnerproxy-app-catalog` and `rentnerproxy-app-pipeline`.

```toml
[dependencies]
rentnerproxy-artifacts = "1"
```

Licensed under the MIT license.
