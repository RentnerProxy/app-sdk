import { equal } from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { contractVersion } from '../../../contracts/v1/primitives.ts'

const root = fileURLToPath(new URL('../../../', import.meta.url))

export const npmName = '@rentnerproxy/app-contracts'
export const uiNpmName = '@rentnerproxy/app-ui'
// Dependency order: a crate is published after everything it depends on.
export const publishedCrates = [
    { name: 'rentnerproxy-artifacts', directory: 'core/artifacts' },
    { name: 'rentnerproxy-app-contracts', directory: 'core/app-contracts' },
    { name: 'rentnerproxy-app-catalog', directory: 'core/app-catalog' },
    { name: 'rentnerproxy-app-pipeline', directory: 'core/app-pipeline' },
    { name: 'rentnerproxy-app-runtime', directory: 'core/app-runtime' },
] as const

interface CargoManifest {
    workspace?: {
        package?: { version?: string }
        dependencies?: Record<string, { version?: string }>
    }
    package?: { name?: string; version?: string | { workspace?: boolean } }
}

function read(path: string) {
    return readFileSync(root + path, 'utf8')
}

function cargo(path: string): CargoManifest {
    return Bun.TOML.parse(read(path))
}

/**
 * Check that the contract, the crates and the npm package carry one version and
 * return it. The crate version is the contract version, so they cannot differ.
 */
export function sdkVersion(): string {
    const workspace = cargo('core/Cargo.toml').workspace
    const version = workspace?.package?.version
    if (typeof version !== 'string')
        throw new Error('core/Cargo.toml needs a workspace version')
    equal(
        contractVersion,
        version,
        'contractVersion must equal the crate version',
    )
    for (const crate of publishedCrates) {
        const manifest = cargo(`${crate.directory}/Cargo.toml`).package
        equal(manifest?.name, crate.name, crate.directory + ' crate name')
        inheritsWorkspaceVersion(manifest?.version, crate.directory)
    }
    for (const name of ['rentnerproxy-artifacts', 'rentnerproxy-app-contracts'])
        equal(
            workspace?.dependencies?.[name]?.version,
            version,
            `${name} workspace dependency version`,
        )
    // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- shape is asserted below
    const npm = JSON.parse(read('packages/app-contracts/package.json')) as {
        name?: string
        version?: string
        dependencies?: Record<string, string>
    }
    // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- shape is asserted below
    const rootManifest = JSON.parse(read('package.json')) as {
        devDependencies?: Record<string, string>
    }
    equal(npm.name, npmName, 'npm package name')
    equal(npm.version, version, 'npm package version')
    equal(
        npm.dependencies?.zod,
        rootManifest.devDependencies?.zod,
        'The package and the repository must use the same Zod range',
    )
    // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- shape is asserted below
    const ui = JSON.parse(read('packages/app-ui/package.json')) as {
        name?: string
        version?: string
        dependencies?: Record<string, string>
    }
    equal(ui.name, uiNpmName, 'UI package name')
    equal(ui.version, version, 'UI package version')
    // The UI package checks records against exactly the contract of its own release.
    equal(
        ui.dependencies?.[npmName],
        version,
        'The UI package must depend on the contract package of the same version',
    )
    equal(
        ui.dependencies?.['@remote-dom/core'],
        rootManifest.devDependencies?.['@remote-dom/core'],
        'The UI package and the repository must pin the same Remote DOM version',
    )
    return version
}

function inheritsWorkspaceVersion(
    version: string | { workspace?: boolean } | undefined,
    directory: string,
) {
    equal(
        typeof version === 'object' && version.workspace === true,
        true,
        directory + ' must inherit the workspace version',
    )
}

if (import.meta.main) {
    const version = sdkVersion()
    const tag = process.env.RELEASE_TAG ?? process.argv[2]
    if (tag !== undefined) {
        equal(tag, 'v' + version, 'The tag must equal v<version>')
    }
    console.log(`SDK version ${version} is consistent.`)
}
