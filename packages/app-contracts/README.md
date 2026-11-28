# @rentnerproxy/app-contracts

The versioned RentnerProxy app contract for TypeScript: Zod schemas, validators and typed HTTP descriptors for app
manifests, releases, candidates, catalogs and the platform and app protocols.

```bash
npm install @rentnerproxy/app-contracts
```

```ts
import { contractVersion, parseAppManifest } from '@rentnerproxy/app-contracts'
import schema from '@rentnerproxy/app-contracts/contracts.schema.json' with { type: 'json' }

const manifest = parseAppManifest(JSON.parse(source))
```

Besides the validators, the package ships the generated JSON documents and the shared fixtures, so an app can test
against exactly the cases the platform checks:

| Export                           | Content                                                       |
| -------------------------------- | ------------------------------------------------------------- |
| `./contracts.schema.json`        | JSON Schema of every contract document                        |
| `./openapi.json`                 | OpenAPI description of the platform and app HTTP surface      |
| `./fixtures.json`                | Manifest, release and catalog fixtures                        |
| `./http-fixtures.json`           | HTTP request and response fixtures                            |
| `./protocol-fixtures.json`       | Protocol document fixtures                                    |
| `./upstream-probe-fixtures.json` | Upstream probe outcomes and the monitoring result they map to |

The package version is the contract version. Additive changes bump the minor version; breaking changes need a new
major version. The package is built from the [RentnerProxy app SDK](https://github.com/RentnerProxy/app-sdk), which
also publishes the matching Rust crates.

Licensed under the MIT license.
