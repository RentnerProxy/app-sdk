import { deepStrictEqual, equal } from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import {
    appendFileSync,
    chmodSync,
    copyFileSync,
    mkdirSync,
    mkdtempSync,
    readFileSync,
    rmSync,
    writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { buildContractDocuments } from '../../../contracts/v1/schemas.ts'
import { shellFiles } from '../../../scripts/app-preview/assets.ts'
import {
    npmName,
    publishedCrates,
    sdkVersion,
    uiNpmName,
} from '../release/check-versions.ts'
import { runToolingSync } from '../native-tools.ts'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const tsSource = 'contracts/v1'
const npmSource = 'packages/app-contracts'
const uiSource = 'packages/app-ui'
const version = sdkVersion()
const npmFile = `rentnerproxy-app-contracts-${version}.tgz`
const uiNpmFile = `rentnerproxy-app-ui-${version}.tgz`
const crateFiles = publishedCrates.map(
    (crate) => `${crate.name}-${version}.crate`,
)
const documents = ['contracts.schema.json', 'openapi.json']
const fixtures = [
    'fixtures.json',
    'extension-fixtures.json',
    'http-fixtures.json',
    'protocol-fixtures.json',
    'ui-kit-fixtures.json',
    'upstream-probe-fixtures.json',
]
const bundleFiles = [
    'LICENSE',
    ...documents,
    'upstream-probe-fixtures.json',
    npmFile,
    uiNpmFile,
    ...crateFiles,
]

function command(bin: string, args: string[], cwd = root) {
    return execFileSync(bin, args, {
        cwd,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'inherit'],
        windowsHide: true,
    }).trim()
}

function bun(args: string[], cwd = root) {
    return command(process.execPath, ['--no-env-file', ...args], cwd)
}

function writeJson(path: string, data: unknown) {
    writeFileSync(path, JSON.stringify(data, null, 4) + '\n')
}

function read(path: string) {
    return readFileSync(path)
}

function verifyCheckout(expectedCommit: string) {
    const commit = command('git', ['rev-parse', 'HEAD'])
    equal(
        commit,
        expectedCommit,
        'The checkout must match the requested commit',
    )
    const dirty = command('git', [
        'status',
        '--porcelain=v1',
        '--untracked-files=all',
        '--',
        tsSource,
        npmSource,
        uiSource,
        'core',
        'scripts',
        '.github/scripts',
        'LICENSE',
        'bun.lock',
        'bunfig.toml',
        'package.json',
        'rust-toolchain.toml',
        'tsconfig.json',
    ])
    equal(dirty, '', 'SDK artifact inputs must match the committed source')
}

function compileTypeScript(
    project: string,
    entry: string,
    options: Record<string, unknown>,
) {
    writeJson(project, {
        compilerOptions: {
            module: 'NodeNext',
            target: 'ES2023',
            strict: true,
            types: [],
            ...options,
        },
        files: [entry],
    })
    bun(['x', '--no-install', 'tsc', '--project', project])
}

function packageTypeScript(directory: string, bundle: string) {
    const packageDir = join(directory, 'npm')
    mkdirSync(packageDir)
    bun([
        'x',
        '--no-install',
        'tsc',
        '--project',
        join(root, npmSource, 'tsconfig.json'),
        '--outDir',
        join(packageDir, 'dist'),
    ])
    for (const file of ['package.json', 'README.md'])
        copyFileSync(join(root, npmSource, file), join(packageDir, file))
    for (const file of ['LICENSE', ...documents])
        copyFileSync(join(bundle, file), join(packageDir, file))
    for (const file of fixtures)
        copyFileSync(join(root, tsSource, file), join(packageDir, file))
    bun(['pm', 'pack', '--ignore-scripts', '--filename', npmFile], packageDir)
    copyFileSync(join(packageDir, npmFile), join(bundle, npmFile))
}

/**
 * Build the UI package against the contract package just built, so its declarations name the
 * contract by its npm name instead of copying the contract sources.
 */
function packageAppUi(
    directory: string,
    bundle: string,
    shellDirectory?: string,
) {
    const packageDir = join(directory, 'ui')
    const contracts = join(directory, 'npm', 'dist')
    mkdirSync(packageDir)
    const project = join(directory, 'ui-tsconfig.json')
    writeJson(project, {
        compilerOptions: {
            module: 'NodeNext',
            target: 'ES2023',
            lib: ['ES2023', 'DOM', 'DOM.Iterable'],
            strict: true,
            types: [],
            rootDir: join(root, uiSource, 'src'),
            outDir: join(packageDir, 'dist'),
            declaration: true,
            rewriteRelativeImportExtensions: true,
            skipLibCheck: true,
            // The contract's declarations need Zod, which the staging directory has not installed.
            paths: {
                [npmName]: [join(contracts, 'index.d.ts')],
                [`${npmName}/schemas`]: [
                    join(contracts, 'public-schemas.d.ts'),
                ],
                zod: [join(root, 'node_modules', 'zod')],
                'zod/*': [join(root, 'node_modules', 'zod', '*')],
            },
        },
        files: ['index.ts', 'react.ts'].map((file) =>
            join(root, uiSource, 'src', file),
        ),
    })
    bun(['x', '--no-install', 'tsc', '--project', project])
    const preview = join(packageDir, 'dist', 'preview.js')
    bun([
        'build',
        join(root, 'scripts', 'app-preview.ts'),
        '--target=bun',
        `--external=${npmName}`,
        `--external=${npmName}/schemas`,
        '--outfile',
        preview,
    ])
    chmodSync(preview, 0o755)
    if (shellDirectory !== undefined) {
        const previewDirectory = join(packageDir, 'preview')
        mkdirSync(previewDirectory)
        for (const file of shellFiles)
            copyFileSync(
                join(shellDirectory, file),
                join(previewDirectory, file),
            )
    }
    for (const file of ['package.json', 'README.md'])
        copyFileSync(join(root, uiSource, file), join(packageDir, file))
    copyFileSync(join(bundle, 'LICENSE'), join(packageDir, 'LICENSE'))
    bun(['pm', 'pack', '--ignore-scripts', '--filename', uiNpmFile], packageDir)
    copyFileSync(join(packageDir, uiNpmFile), join(bundle, uiNpmFile))
}

function packageRust(directory: string, bundle: string, verify: boolean) {
    const target = join(directory, 'target')
    // The workspace form builds an overlay registry, so crates that depend on
    // each other verify before any of them is published.
    command(
        'cargo',
        [
            'package',
            '--locked',
            '--workspace',
            '--exclude',
            'app-sdk-tooling',
            '--target-dir',
            target,
            ...(verify ? [] : ['--no-verify']),
        ],
        join(root, 'core'),
    )
    for (const file of crateFiles)
        copyFileSync(join(target, 'package', file), join(bundle, file))
}

function buildBundle(
    directory: string,
    expectedCommit: string,
    verify: boolean,
    shellDirectory?: string,
) {
    const bundle = join(directory, 'bundle')
    mkdirSync(bundle, { recursive: true })
    copyFileSync(join(root, 'LICENSE'), join(bundle, 'LICENSE'))
    copyFileSync(
        join(root, tsSource, 'upstream-probe-fixtures.json'),
        join(bundle, 'upstream-probe-fixtures.json'),
    )
    for (const [file, document] of Object.entries(buildContractDocuments())) {
        const rendered = JSON.stringify(document, null, 4) + '\n'
        equal(rendered, readFileSync(join(root, tsSource, file), 'utf8'), file)
        writeFileSync(join(bundle, file), rendered)
    }
    packageTypeScript(directory, bundle)
    packageAppUi(directory, bundle, shellDirectory)
    packageRust(directory, bundle, verify)
    const manifest = runToolingSync<{ sha256: Record<string, string> }>(
        'contracts-bundle',
        {
            version,
            sourceCommit: expectedCommit,
            directory: bundle,
            files: bundleFiles,
        },
    )
    writeJson(join(bundle, 'manifest.json'), manifest)
    const sums = Object.entries(manifest.sha256)
        .concat([
            [
                'manifest.json',
                createHash('sha256')
                    .update(read(join(bundle, 'manifest.json')))
                    .digest('hex'),
            ],
        ])
        .toSorted(([left], [right]) => left.localeCompare(right))
        .map(([file, sha]) => `${sha}  ${file}\n`)
        .join('')
    writeFileSync(join(bundle, 'SHA256SUMS'), sums)
    return bundle
}

function smokeTypeScript(directory: string, bundle: string) {
    mkdirSync(directory)
    copyFileSync(join(bundle, npmFile), join(directory, npmFile))
    writeJson(join(directory, 'package.json'), {
        name: 'app-contracts-consumer',
        private: true,
        type: 'module',
        dependencies: { [npmName]: 'file:./' + npmFile },
    })
    bun(['install', '--ignore-scripts'], directory)
    const installed = join(directory, 'node_modules', npmName)
    for (const file of ['LICENSE', ...documents])
        deepStrictEqual(
            read(join(installed, file)),
            read(join(bundle, file)),
            file,
        )
    for (const file of fixtures)
        deepStrictEqual(
            read(join(installed, file)),
            read(join(root, tsSource, file)),
            file,
        )
    const entry = join(directory, 'main.ts')
    writeFileSync(
        entry,
        `import { contractVersion, parseAppManifest, prepareHttpRequest, type AppManifest } from '${npmName}'
import fixtures from '${npmName}/fixtures.json' with { type: 'json' }
import probes from '${npmName}/upstream-probe-fixtures.json' with { type: 'json' }
import schema from '${npmName}/contracts.schema.json' with { type: 'json' }
import openapi from '${npmName}/openapi.json' with { type: 'json' }
import { appManifest, commit } from '${npmName}/schemas'
const { manifest } = fixtures
const app: AppManifest = parseAppManifest(manifest)
const readiness = prepareHttpRequest('getAppReadiness')
if (app.id !== manifest.id || contractVersion !== '${version}' ||
    appManifest.parse(manifest).id !== manifest.id || commit.safeParse('A'.repeat(40)).success ||
    openapi.info.version !== contractVersion ||
    schema.$id !== 'urn:rentnerproxy:app-contracts:' + contractVersion ||
    probes.cases.length === 0 ||
    readiness.method !== 'GET' || readiness.socket !== 'app.sock' || readiness.path !== '/app/v1/ready')
    throw new Error('Installed SDK failed the manifest, schema, probe fixture or readiness check')
`,
    )
    compileTypeScript(join(directory, 'tsconfig.json'), entry, {
        resolveJsonModule: true,
    })
    // Prefer Node, the runtime of most npm consumers; Bun runs the same output.
    command(Bun.which('node') ?? process.execPath, ['main.js'], directory)
}

function smokeAppUi(
    directory: string,
    bundle: string,
    shellDirectory?: string,
) {
    mkdirSync(directory)
    for (const file of [npmFile, uiNpmFile])
        copyFileSync(join(bundle, file), join(directory, file))
    const contracts = 'file:./' + npmFile
    writeJson(join(directory, 'package.json'), {
        name: 'app-ui-consumer',
        private: true,
        type: 'module',
        dependencies: {
            [npmName]: contracts,
            [uiNpmName]: 'file:./' + uiNpmFile,
            '@happy-dom/global-registrator': '21.0.4',
            react: '19.3.1',
            'react-dom': '19.3.1',
        },
        // The contract version is not on npm yet; the UI package uses the one built here.
        overrides: { [npmName]: contracts },
    })
    bun(['install', '--ignore-scripts'], directory)
    const installed = join(directory, 'node_modules', uiNpmName)
    const help = bun(['run', 'rentnerproxy-app-preview', '--help'], directory)
    equal(help.startsWith('Usage: rentnerproxy-app-preview --ui'), true)
    if (shellDirectory !== undefined) {
        for (const file of shellFiles)
            deepStrictEqual(
                read(join(installed, 'preview', file)),
                read(join(shellDirectory, file)),
                file,
            )
    }
    writeFileSync(
        join(directory, 'main.ts'),
        `import { GlobalRegistrator } from '@happy-dom/global-registrator'
GlobalRegistrator.register()
const { createElement } = await import('react')
const { createRemoteUiConnection } = await import('${uiNpmName}')
const { Button, mountAppUi } = await import('${uiNpmName}/react')
const sent: unknown[] = []
const remote = createRemoteUiConnection((records) => sent.push(...records))
remote.connection.mutate([[0, '~', { id: '1', type: 1, element: 'ui-badge', properties: { tone: 'positive', label: 'Up' }, children: [] }, 0]])
remote.flush()
let ready: unknown
const mounted = mountAppUi(createElement(Button, { label: 'Check', onPress: () => {} }), {
    host: { postMessage: (message: unknown) => { ready = message } },
    nonce: 'smoke',
})
await new Promise((resolve) => setTimeout(resolve, 10))
mounted.unmount()
if (sent.length !== 1 || JSON.stringify(ready) !== JSON.stringify({ type: 'runtime:ready', nonce: 'smoke' }) ||
    customElements.get('ui-button') === undefined)
    throw new Error('Installed UI package failed the record, handshake or element check')
`,
    )
    bun(['main.ts'], directory)
}

function smokeRust(directory: string, bundle: string) {
    mkdirSync(join(directory, 'src'), { recursive: true })
    for (const file of crateFiles)
        command('tar', ['-xf', join(bundle, file), '-C', directory], directory)
    for (const crate of publishedCrates) {
        const crateDir = join(directory, `${crate.name}-${version}`)
        deepStrictEqual(
            read(join(crateDir, 'LICENSE')),
            read(join(bundle, 'LICENSE')),
            crate.name + ' LICENSE',
        )
        equal(read(join(crateDir, 'README.md')).length > 0, true, crate.name)
    }
    const contractsDir = join(
        directory,
        `rentnerproxy-app-contracts-${version}`,
    )
    deepStrictEqual(
        read(join(contractsDir, 'contracts.schema.json')),
        read(join(bundle, 'contracts.schema.json')),
        'contracts.schema.json',
    )
    deepStrictEqual(
        read(join(contractsDir, 'upstream-probe-fixtures.json')),
        read(join(root, tsSource, 'upstream-probe-fixtures.json')),
        'upstream-probe-fixtures.json',
    )
    copyFileSync(
        join(root, tsSource, 'fixtures.json'),
        join(directory, 'fixtures.json'),
    )
    const dependencies = publishedCrates
        .map((crate) => `${crate.name} = "=${version}"`)
        .join('\n')
    const patches = publishedCrates
        .map((crate) => `${crate.name} = { path = "${crate.name}-${version}" }`)
        .join('\n')
    writeFileSync(
        join(directory, 'Cargo.toml'),
        `[package]
name = "sdk-consumer"
version = "0.0.0"
edition = "2024"

[dependencies]
${dependencies}
serde_json = "1.0"

# The crates are not necessarily on crates.io yet; use the packaged sources.
[patch.crates-io]
${patches}
`,
    )
    writeFileSync(
        join(directory, 'src/main.rs'),
        `use rentnerproxy_app_catalog::CatalogError;
use rentnerproxy_app_contracts::{
    CONTRACT_SCHEMA, CONTRACT_VERSION, Contracts, HttpMethod, HttpOperation, HttpRequestOptions,
    HttpSocket, PROTOCOL_VERSION, ProtocolContracts, UPSTREAM_PROBE_FIXTURES,
};
use serde_json::{Value, json};

fn main() {
    let fixture: Value = serde_json::from_str(include_str!("../fixtures.json")).unwrap();
    let contracts = Contracts::new().unwrap();
    contracts.validate_manifest(&fixture["manifest"]).unwrap();
    assert!(contracts.validate_manifest(&json!({})).is_err());
    let readiness = ProtocolContracts::new().unwrap()
        .prepare_http_request(HttpOperation::GetAppReadiness, HttpRequestOptions::default())
        .unwrap();
    assert_eq!(readiness.method(), HttpMethod::Get);
    assert_eq!(readiness.socket(), HttpSocket::App);
    assert_eq!(readiness.path(), "/app/v1/ready");
    assert_eq!(CONTRACT_VERSION, "${version}");
    assert_eq!(PROTOCOL_VERSION, "1.3.0");
    let schema: Value = serde_json::from_str(CONTRACT_SCHEMA).unwrap();
    assert_eq!(schema["$id"], format!("urn:rentnerproxy:app-contracts:{CONTRACT_VERSION}"));
    let probes: Value = serde_json::from_str(UPSTREAM_PROBE_FIXTURES).unwrap();
    assert!(!probes["cases"].as_array().unwrap().is_empty());
    assert_eq!(rentnerproxy_artifacts::digest(b"").len(), 64);
    assert!(rentnerproxy_app_pipeline::package::execute("unknown", json!({})).is_err());
    assert_eq!(CatalogError::new("failed").to_string(), "failed");
    assert_eq!(rentnerproxy_app_runtime::CONTRACT_VERSION, CONTRACT_VERSION);
    let database = "postgresql://role:secret@localhost/role?socket=/run/rentnerproxy/app-db&max=4";
    assert!(rentnerproxy_app_runtime::AppDatabase::parse(database).is_ok());
}
`,
    )
    command(
        'cargo',
        ['run', '--target-dir', join(directory, 'target')],
        directory,
    )
}

const [output, expectedCommit, shellDirectory, ...extra] = process.argv.slice(2)
if (!output || !expectedCommit || extra.length)
    throw new Error(
        'Expected the output directory, exact checkout commit and optional Platform shell directory',
    )
verifyCheckout(expectedCommit)
const staging = mkdtempSync(join(tmpdir(), 'app-sdk-'))
try {
    // Only the first build runs the full crate verification; the second proves reproducibility.
    const first = buildBundle(
        join(staging, 'first'),
        expectedCommit,
        true,
        shellDirectory,
    )
    const second = buildBundle(
        join(staging, 'second'),
        expectedCommit,
        false,
        shellDirectory,
    )
    const files = [...bundleFiles, 'manifest.json', 'SHA256SUMS']
    for (const file of files)
        deepStrictEqual(
            read(join(first, file)),
            read(join(second, file)),
            file + ' is not reproducible',
        )
    smokeTypeScript(join(staging, 'consumer-ts'), first)
    smokeAppUi(join(staging, 'consumer-ui'), first, shellDirectory)
    smokeRust(join(staging, 'consumer-rust'), first)
    verifyCheckout(expectedCommit)
    const destination = resolve(output)
    mkdirSync(destination)
    for (const file of files)
        copyFileSync(join(first, file), join(destination, file))
    const githubOutput = process.env.GITHUB_OUTPUT
    if (githubOutput) appendFileSync(githubOutput, `version=${version}\n`)
    console.log(`Verified SDK ${version} packages for ${expectedCommit}.`)
} finally {
    rmSync(staging, { recursive: true, force: true })
}
