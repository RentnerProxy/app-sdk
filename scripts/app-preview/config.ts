import {
    currentProtocolVersion,
    negotiateVersions,
    parseAppManifest,
    validateAppUi,
} from '@rentnerproxy/app-contracts'
import {
    hostTableCellsRequest,
    uiExtensions,
} from '@rentnerproxy/app-contracts/schemas'
import { basename, dirname, resolve } from 'node:path'

const documentLimit = 4 * 1024 * 1024
const declarationKeys = [
    'x-rentnerproxy-ui',
    'x-rentnerproxy-extensions',
    'x-rentnerproxy-native-ui',
] as const

const defaultHosts = [
    {
        id: '39def303-0df8-428d-b68e-28310601e96e',
        domains: ['web.example.test'],
    },
    {
        id: '9505b365-5484-4082-8aaf-9a4ffbefb826',
        domains: ['api.example.test'],
    },
]

export type JsonRecord = Record<string, unknown>

export function isRecord(value: unknown): value is JsonRecord {
    return typeof value === 'object' && value !== null && !Array.isArray(value)
}

async function readJson(path: string): Promise<unknown> {
    const file = Bun.file(path)
    const info = await file.stat()
    if (!info.isFile() || info.size === 0 || info.size > documentLimit)
        throw new Error(`Expected a JSON file no larger than 4 MiB: ${path}`)
    try {
        return await file.json()
    } catch {
        throw new Error(`Invalid JSON: ${path}`)
    }
}

export async function readPreviewConfig(
    manifestPath: string,
    mockPath?: string,
) {
    let raw = await readJson(manifestPath)
    if (basename(manifestPath) === 'app.config.json' && isRecord(raw)) {
        raw = {
            target: 'linux-amd64',
            source: { repositoryId: '1', commit: '0'.repeat(40) },
            ...raw,
        }
    }
    const manifest = parseAppManifest(raw)
    if (!manifest.ui)
        throw new Error('The app manifest must declare a UI to preview')
    const document = await readJson(
        resolve(dirname(manifestPath), manifest.api),
    )
    if (!isRecord(document))
        throw new Error('Expected an OpenAPI document object')
    validateAppUi(manifest, document)

    const { uiBridge: uiBridgeVersion } = negotiateVersions(manifest.requires, {
        appProtocol: currentProtocolVersion,
        platformApi: currentProtocolVersion,
        uiBridge: currentProtocolVersion,
    })
    const mock = mockPath === undefined ? {} : await readJson(mockPath)
    if (!isRecord(mock)) throw new Error('Expected a mock configuration object')
    const hosts =
        mock.hosts === undefined ? defaultHosts : readMockHosts(mock.hosts)
    const operations = mock.operations ?? {}
    if (!isRecord(operations) || !Object.values(operations).every(isRecord))
        throw new Error(
            'Expected mock operations keyed by operation ID with object responses',
        )
    const responses = new Map(
        Object.entries(operations).filter(
            (entry): entry is [string, JsonRecord] => isRecord(entry[1]),
        ),
    )
    const extensionDocument = uiExtensions.safeParse(
        document['x-rentnerproxy-extensions'],
    )
    const columnOperations = new Set(
        extensionDocument.success
            ? extensionDocument.data.extensions.flatMap(({ target, entry }) =>
                  target === 'proxyHosts.table.column' ? [entry] : [],
              )
            : [],
    )
    const openapi = Object.fromEntries(
        declarationKeys.flatMap((key) =>
            Object.hasOwn(document, key) ? [[key, document[key]]] : [],
        ),
    )
    return {
        manifest,
        entrypoint: manifest.ui.entrypoint.slice('ui/'.length),
        uiBridgeVersion,
        openapi,
        hosts,
        paths: isRecord(document.paths) ? document.paths : {},
        columnOperations,
        responses,
    }
}

function readMockHosts(value: unknown) {
    if (!Array.isArray(value) || value.length > 100)
        throw new Error('Expected up to 100 mock hosts')
    const hosts = value.map((host: unknown) => {
        if (
            !isRecord(host) ||
            typeof host.id !== 'string' ||
            !Array.isArray(host.domains)
        )
            throw new Error('Expected mock hosts with an id and domains')
        const domains = host.domains.filter(
            (domain: unknown): domain is string =>
                typeof domain === 'string' &&
                domain.length > 0 &&
                domain.length <= 253,
        )
        if (
            domains.length !== host.domains.length ||
            domains.length === 0 ||
            domains.length > 16
        )
            throw new Error('Expected 1 to 16 domains per mock host')
        return { id: host.id, domains }
    })
    if (
        hosts.length &&
        !hostTableCellsRequest.safeParse({
            proxyHostIds: hosts.map(({ id }) => id),
        }).success
    )
        throw new Error('Expected unique mock host UUIDs')
    return hosts
}
