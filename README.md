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
- `packages/app-ui` holds the browser runtime for app UIs that the platform draws.

## Packages

| Package                                                 | Install                                   | Purpose                                                                            |
| ------------------------------------------------------- | ----------------------------------------- | ---------------------------------------------------------------------------------- |
| [`@rentnerproxy/app-contracts`](packages/app-contracts) | `npm install @rentnerproxy/app-contracts` | Zod schemas, validators, typed HTTP descriptors, JSON Schema, OpenAPI and fixtures |
| [`@rentnerproxy/app-ui`](packages/app-ui)               | `npm install @rentnerproxy/app-ui`        | UI bridge runtime, UI kit elements and React components for remotely drawn app UIs |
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

### Protocol version

The platform API, the app protocol and the UI bridge share one protocol version, `PROTOCOL_VERSION` in the Rust crate
and `currentProtocolVersion` in the package. It is not the contract version: it rises only when a release adds
protocol features that an app may need, and it stays within major 1.

| Protocol | Contract | What it adds                                                                                                                     |
| -------- | -------- | -------------------------------------------------------------------------------------------------------------------------------- |
| 1.0.0    | 1.0.0    | The first stable protocol.                                                                                                       |
| 1.1.0    | 1.4.0    | `abortLegacyHandoff`, `offered` and `refused` in `LegacyHandoffStatus`, and `results` in `x-rentnerproxy-access` (list filters). |
| 1.2.0    | 1.5.0    | `permissionKeys` in the UI bridge `context` message: the app's permission keys that the current user holds.                      |
| 1.3.0    | 1.7.0    | Remote rendering with the UI kit: `rendering` in `connected`, and the `remote:mutate`, `remote:event` and `toast` messages.      |

- A platform advertises the version it implements at installation, in the bootstrap descriptor and in the platform
  context. It checks an app's `requires.platformApi`, `requires.appProtocol` and `requires.uiBridge` ranges against that
  version, so an app that needs a newer feature declares `>=1.1.0 <2.0.0` and a platform below 1.1.0 refuses to install
  it. An app that declares `>=1.0.0 <2.0.0` runs on every platform of major 1 and must not use newer features.
- The version an app runs with is negotiated per app from its manifest, not taken from the platform. For
  `appProtocol`, `platformApi` and `uiBridge` (only when the app declares a UI), the negotiated version is the lower
  bound of the `requires` range. It must be at most the version the platform implements and must satisfy the range;
  otherwise the app is incompatible. `>=1.0.0 <2.0.0` negotiates 1.0.0 and `>=1.1.0 <2.0.0` negotiates 1.1.0, so an
  app built for 1.0.0 keeps being bootstrapped with 1.0.0 on a 1.1.0 platform. `Contracts::negotiate_versions` in the
  Rust crate and `negotiateVersions(requires, environment)` in the package implement the rule; platforms and the
  candidate smoke use them, and an app should compare the versions it receives with its own negotiated ones instead of
  a hard-coded constant.
- An app reports in `GET /app/v1/ready` the protocol version it speaks. That is the version of the bootstrap
  descriptor, which is the negotiated version, capped at the version the app was built for. The
  platform accepts any version of major 1 that its own version and the app's `requires.appProtocol` admit; it must not
  compare it for equality with its own version. `rentnerproxy-app-runtime` reports exactly that.
- Provider registrations keep the provider API version `1.0.0`, and UI bridge messages keep `bridgeVersion` `1.0.0`:
  both are wire versions of their own and do not move with the protocol version.
- The bootstrap descriptor and the readiness document accept any protocol version of major 1, because the manifest
  ranges decide compatibility. Do not pin a single version in an app.

#### Permission keys in the UI context

An app UI runs in a sandboxed iframe and cannot ask which of the app's permissions the current user holds. Since
protocol 1.2.0 the host tells it in the UI bridge `context` message: `permissionKeys` lists the keys from the manifest
`permissions` that the user holds, as the manifest declares them (without the app ID), unique and in ascending ASCII
order, at most 64. The UI can then show a read-only view instead of a form whose save fails with `403`.

- An app that wants the keys declares `requires.uiBridge` `>=1.2.0 <2.0.0`.
- A host sends `permissionKeys` only to apps whose negotiated `uiBridge` is 1.2.0 or newer, and always includes it
  for them. An empty array means that the user holds none of the keys.
- A host never sends it to an app on an older bridge version, because the strict validators of those apps reject
  unknown members.
- The keys only help the UI choose what to show. The platform still enforces `x-rentnerproxy-access` on every call.
- `bridgeVersion` in `runtime:bootstrap` stays the literal `1.0.0`. The negotiated `uiBridge` version, not
  `bridgeVersion`, decides whether the context carries the keys.

## Remote rendering

From UI bridge 1.3.0 an app can have the platform draw its UI. The app still runs in its sandboxed iframe, renders
UI kit elements such as `ui-badge` or `ui-data-table` with Remote DOM, and answers `connected` with
`rendering: "remote"`. The platform keeps the iframe hidden and draws its own components.

- `remote:mutate` carries ordered Remote DOM mutation records. Listener functions stay in the app; records only
  flag them, and the platform reports events with `remote:event`.
- The platform applies a batch only as a whole, after checking every element, property, slot and child against
  `uiKitCatalog`, `uiKitAccepts` and `uiKitLimits`. A batch that fails retires the frame.
- Text in the UI kit is plain: localize it with the `locale` of the context. Tab selection, table state and form
  drafts stay in the platform; events tell the app what happened.
- `toast` asks the platform for a toast that names the app.

An app that renders remotely requires `uiBridge` `>=1.3.0 <2.0.0`. [`@rentnerproxy/app-ui`](packages/app-ui) implements
the app side: the bridge handshake, the UI kit elements, the record conversion and React components.

```ts
import { Badge, Button, Stack, mountAppUi, useAppCall } from '@rentnerproxy/app-ui/react'

mountAppUi(<App />)
```

## UI extensions

An app places its UI in the platform with the `x-rentnerproxy-extensions` member of its OpenAPI document. The
platform draws every extension with its own components; an app gets a navigation entry only through `app.page`.

```json
"x-rentnerproxy-extensions": {
    "version": "1.0.0",
    "extensions": [
        { "target": "app.page", "id": "checks", "title": { "en": "Health checks", "de": "Prüfungen" },
          "permission": "view", "entry": "overview", "navigation": { "group": "operations", "icon": "activity" } },
        { "target": "proxyHosts.table.column", "id": "availability", "title": "Upstream availability",
          "permission": "view", "entry": "get-host-cells", "action": "monitoring" },
        { "target": "proxyHosts.table.rowAction", "id": "monitoring", "title": "Monitoring", "entry": "host" }
    ]
}
```

| Target                       | `entry`                          | The platform                                                                               |
| ---------------------------- | -------------------------------- | ------------------------------------------------------------------------------------------ |
| `app.page`                   | A route from `x-rentnerproxy-ui` | Adds the page to the navigation group with an icon from `uiExtensionIcons`.                |
| `proxyHosts.table.column`    | A UI operation                   | Sends a `HostTableCellsRequest` per table page and draws the `HostTableCellsResult` cells. |
| `proxyHosts.table.rowAction` | A route                          | Adds a row menu entry that opens the route for the host in a dialog.                       |

- A column operation declares `results` in `x-rentnerproxy-access` on `proxy.hosts.read.v1` with `listField` `cells`
  and `resourceIdField` `proxyHostId`, and the manifest requests that capability. The platform asks only about the
  hosts the grants cover for the user and drops every other cell.
- `permission` hides an entry from users without that key. Operations still enforce their own access.
- Limits: 32 entries, 8 pages, 2 columns and 4 row actions; IDs are unique and a column `action` names a declared
  row action.
- Platforms read the document leniently and skip invalid entries, and platforms before the catalog ignore it. Check it
  with `checkUiExtensions(manifest, api)` or `check_ui_extensions`; candidate admission runs the same check.

## Legacy handoff

An official app takes over a built-in feature domain, such as `monitoring`, with the handoff operations. The domain
equals a provider profile that the manifest declares. The calls run on `core.sock` for the active generation of the
installation:

| Operation               | Request                                                           | Result                                                       |
| ----------------------- | ----------------------------------------------------------------- | ------------------------------------------------------------ |
| `getLegacyHandoff`      | none                                                              | `LegacyHandoffStatus`: `platform`, `exported` or `committed` |
| `beginLegacyHandoff`    | `Idempotency-Key`                                                 | `exported` with the digest and part count, or `committed`    |
| `readLegacyHandoffPart` | `{ digest, sequence }`                                            | `{ sequence, part }`                                         |
| `commitLegacyHandoff`   | `Idempotency-Key`, `{ digest }`                                   | `committed`                                                  |
| `abortLegacyHandoff`    | `Idempotency-Key`, `{ digest, reason, detail? }` (protocol 1.1.0) | `platform` after the platform restored its state             |

`abortLegacyHandoff` is `POST /platform/v1/legacy-handoffs/{domain}/abort`. An app calls it when it refuses the export
or cannot import it, so built-in features resume instead of staying paused until an administrator resets the
installation.

- **When:** only while the handoff of the domain is `exported` and not committed, and only by the installation that
  began it. A committed handoff answers `409` with the problem code `handoffCommitted`. Another installation, or a
  digest that differs from the recorded export, answers `409 conflict`. A key reused with other input answers `409
idempotencyConflict`. Without a handoff of the domain, abort has nothing to undo and returns `platform`.
- **Effect:** the platform deletes the export, runs the `restore` of the domain source, returns the domain to the
  platform, resumes built-in features and records the reason and time for administrators. The app may call begin again
  afterwards, which fixes a fresh export; its digest changes only when the exported parts change.
- **Request:** `reason` is `invalidExport`, `unsupportedFormat`, `importFailed` or `other`. `detail` is optional, at
  most 500 characters without control characters, and must contain no value from the export (no credentials, host
  names or addresses), because administrators see it.
- **Idempotency:** repeat an interrupted abort with the same key and input to get the same result.

`LegacyHandoffStatus` carries two optional members since protocol 1.1.0. The platform sends them only to
installations whose manifest requires platform API 1.1.0 or newer, and readers accept documents without them.

| State       | `offered`                                                                                              | `refused`                                                                                |
| ----------- | ------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------- |
| `platform`  | `true`: the platform offers a source, so begin exports. `false`: it does not yet, begin answers `404`. | The last abort of this installation (`{ reason, at }`), or `null` when it never aborted. |
| `exported`  | Always `true`.                                                                                         | The refusal that preceded the current export, or `null`.                                 |
| `committed` | Always `true`.                                                                                         | `null`: committing clears it.                                                            |

An app that sees `offered: false` waits and reads the status again later, instead of probing begin.

### Digest of an export

`digest` is lowercase hexadecimal SHA-256 of one UTF-8 text. The text joins these lines with a single line feed (`\n`)
and no trailing one:

1. the label `rentnerproxy-legacy-feature-handoff-v1`,
2. the domain, such as `monitoring`,
3. the part count in decimal,
4. the hash of each part in sequence order, where the hash of a part is the lowercase hexadecimal SHA-256 of its
   compact `JSON.stringify` form as UTF-8.

```ts
import { createHash } from 'node:crypto'

const sha = (text: string) =>
    createHash('sha256').update(text, 'utf8').digest('hex')
const digest = (domain: string, parts: unknown[]) =>
    sha(
        [
            'rentnerproxy-legacy-feature-handoff-v1',
            domain,
            String(parts.length),
            ...parts.map((part) => sha(JSON.stringify(part))),
        ].join('\n'),
    )
```

An export without parts has the digest of the three lines label, domain and `0`. The platform computes the digest when
it fixes the export (`exportDigest` in the platform's `web/src/server/LegacyHandoff/journal.server.ts`, label in
`web/src/config/legacy-handoff.config.ts`). An app can recompute it from the parts it read to verify that it holds the
whole export before it commits: hash `JSON.stringify` of each part as parsed from the response.

## Incident text

`SetIncident` accepts plain one-line text for `title` and `message`. The SDK rejects link-like text: after ASCII-only
lowercasing, any occurrence of a URL scheme followed by `://`, of `mailto:` or of `www.` anywhere in the text, also
inside a longer word such as `awww.example`. Write host names without a leading `www.` and avoid URLs.

## UI operation access

An app declares the operations its UI may call in the OpenAPI document that the manifest names as `api`. Each
`post` operation at `/app/v1/api/{operationId}`, where the path suffix equals `operationId`, carries an
`x-rentnerproxy-access` member that the platform enforces on every call. Validate it with `operationAccess` from
`@rentnerproxy/app-contracts/schemas`, or with the `OperationAccess` protocol document.

```json
"x-rentnerproxy-access": {
    "permissionKey": "monitoring-read",
    "results": {
        "capability": { "id": "proxy.hosts.read.v1", "scope": "proxyHosts" },
        "listField": "hosts",
        "resourceIdField": "hostId"
    }
}
```

- `permissionKey` is required: a key from the manifest `permissions`. The platform requires the user to hold it.
  The platform ignores an operation whose key the manifest does not declare. The UI learns which keys the user holds
  from `permissionKeys` in the UI context (UI bridge 1.2.0).
- `resource` is optional and guards a request that names one resource: `capability` is a capability from the manifest
  and `resourceIdField` the member of the request body that holds the resource ID as a string. The platform checks
  that the user may use that resource under the capability.
- `results` is optional, needs platform API 1.1.0 and filters a list response per user. `capability` is a capability
  from the manifest, `listField` the response member that holds the list and `resourceIdField` the member of each item
  that holds its resource ID. The platform drops every item whose resource the user may not see.
- Field names are at most 64 ASCII letters, digits and underscores, starting with a letter. `null` is invalid for
  `resource` and `results`: omit the member. Unknown members make the platform ignore the operation, and a platform
  below 1.1.0 rejects `results` and drops the operation, so an app that uses it requires `platformApi` `>=1.1.0 <2.0.0`.
- The 200 response schema of an operation with `results` must be filterable, or the platform ignores the operation:
    - It is an object schema with `additionalProperties: false` and only `listField` and an optional `nextCursor` as
      properties, without `allOf`, `anyOf` or `oneOf`. `nextCursor` has the type `string`, `["string", "null"]` or
      `["null", "string"]`.
    - `listField` is an `array` schema without composition. Its `items` are an `object` schema without composition
      that lists `resourceIdField` in `required` and declares it as `type: "string"`.
    - Local `$ref` references are resolved before the check.

Call `validateAppUi` before compiling or packaging an app. Pass the manifest with the target and source filled in,
and the decoded OpenAPI document named by the manifest. The function returns the validated manifest and throws a
`ContractError` on invalid UI extensions or result policies, including result policies in apps without extensions.

```ts
import { validateAppUi } from '@rentnerproxy/app-contracts'

validateAppUi(
    { ...appConfig, target, source },
    await Bun.file('api/openapi.json').json(),
)
```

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
