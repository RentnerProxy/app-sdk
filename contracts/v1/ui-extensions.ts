import { z } from 'zod'
import { permissionKey } from './manifest.ts'
import { recordId, timestamp } from './primitives.ts'

/** The extension catalog version this contract describes. */
export const uiExtensionCatalogVersion = '1.0.0'

/** The most entries one document declares, and the most of each target. */
export const uiExtensionLimits = {
    entries: 32,
    pages: 8,
    hostColumns: 2,
    hostActions: 4,
} as const

/** The navigation groups an app page may join. */
export const uiNavigationGroups = [
    'operations',
    'security',
    'administration',
    'apps',
    'records',
] as const

/** The platform icons an app page may show, named like their lucide icons. */
export const uiExtensionIcons = [
    'activity',
    'archive',
    'bell',
    'boxes',
    'calendar',
    'chart-column',
    'chart-line',
    'cloud',
    'container',
    'cpu',
    'database',
    'file-text',
    'gauge',
    'globe',
    'hard-drive',
    'heart-pulse',
    'key-round',
    'layers',
    'list-checks',
    'lock',
    'mail',
    'map',
    'network',
    'puzzle',
    'radar',
    'route',
    'scale',
    'server',
    'settings',
    'shield',
    'shield-check',
    'terminal',
    'users-round',
    'workflow',
    'wrench',
    'zap',
] as const

/** Text a host table cell or extension shows; it never starts or ends with white space. */
function text(maxLength: number) {
    return z
        .string()
        .regex(
            new RegExp(
                '^[^\\p{Cc}\\p{Cs}\\s](?:[^\\p{Cc}\\p{Cs}]{0,' +
                    (maxLength - 2) +
                    '}[^\\p{Cc}\\p{Cs}\\s])?$',
                'u',
            ),
        )
}

const label = text(60).describe(
    'At most 60 characters, without control characters and without leading or trailing white space.',
)
const translatedLabel = z
    .union([
        label,
        z.strictObject({
            en: label,
            de: label.optional(),
        }),
    ])
    .describe(
        'Plain text, or English text with an optional German translation. The platform shows the German text to German users and the English text otherwise.',
    )
const route = recordId.describe(
    'A route the app declares in x-rentnerproxy-ui. overview always exists.',
)
const entry = {
    id: recordId.describe('Unique among all entries of the document.'),
    title: translatedLabel,
    permission: permissionKey
        .optional()
        .describe(
            'A key from the manifest permissions. The platform offers the entry only to users who hold it; operations still enforce their own x-rentnerproxy-access.',
        ),
}

const appPage = z
    .strictObject({
        target: z.literal('app.page'),
        ...entry,
        entry: route,
        navigation: z.strictObject({
            group: z.enum(uiNavigationGroups),
            icon: z.enum(uiExtensionIcons),
        }),
    })
    .describe(
        'A page in the platform navigation. The platform owns the page frame, the navigation entry and its icon; an app gets a navigation entry only through this target.',
    )
const hostColumn = z
    .strictObject({
        target: z.literal('proxyHosts.table.column'),
        ...entry,
        entry: recordId.describe(
            'The operationId of a post operation at /app/v1/api/{operationId}. Its request is a HostTableCellsRequest and its 200 response a HostTableCellsResult. Its x-rentnerproxy-access declares results on proxy.hosts.read.v1 with listField cells and resourceIdField proxyHostId, so the platform drops every cell the user may not see.',
        ),
        action: recordId
            .optional()
            .describe('The id of a row action that a click on a cell opens.'),
    })
    .describe(
        'A column in the proxy host table. The platform asks the operation once per visible page, only about the hosts the grants of the app cover for the user, and draws the cells itself.',
    )
const hostRowAction = z
    .strictObject({
        target: z.literal('proxyHosts.table.rowAction'),
        ...entry,
        entry: route,
    })
    .describe(
        'An entry in the row menu of the proxy host table, offered for the hosts the grants of the app cover. It opens the route for the host in a platform dialog.',
    )

const extensionEntry = z.discriminatedUnion('target', [
    appPage,
    hostColumn,
    hostRowAction,
])
type ExtensionEntry = z.infer<typeof extensionEntry>

/** Unique IDs, the limit of each target, and cell actions that name a declared row action. */
function consistentEntries(entries: readonly ExtensionEntry[]) {
    const count = (target: ExtensionEntry['target']) =>
        entries.filter((candidate) => candidate.target === target).length
    const actions = new Set(
        entries.flatMap((candidate) =>
            candidate.target === 'proxyHosts.table.rowAction'
                ? [candidate.id]
                : [],
        ),
    )
    return (
        new Set(entries.map(({ id }) => id)).size === entries.length &&
        count('app.page') <= uiExtensionLimits.pages &&
        count('proxyHosts.table.column') <= uiExtensionLimits.hostColumns &&
        count('proxyHosts.table.rowAction') <= uiExtensionLimits.hostActions &&
        entries.every(
            (candidate) =>
                candidate.target !== 'proxyHosts.table.column' ||
                candidate.action === undefined ||
                actions.has(candidate.action),
        )
    )
}

export const uiExtensions = z
    .strictObject({
        version: z
            .literal(uiExtensionCatalogVersion)
            .describe('The extension catalog version the document targets.'),
        extensions: z.array(extensionEntry).max(uiExtensionLimits.entries),
    })
    .refine(({ extensions }) => consistentEntries(extensions))
    .describe(
        'The x-rentnerproxy-extensions member of the OpenAPI document. Entry IDs are unique; a document declares at most 8 app.page, 2 proxyHosts.table.column and 4 proxyHosts.table.rowAction entries, and a column action names a declared row action. Older platforms ignore the member, so an app that also needs to run there keeps its ui slots.',
    )

const proxyHostId = z
    .string()
    .regex(
        /^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/,
    )
    .describe('A platform proxy host ID: a lowercase UUID.')

export const hostTableCellsRequest = z
    .strictObject({
        proxyHostIds: z.array(proxyHostId).min(1).max(100),
    })
    .refine(
        ({ proxyHostIds }) =>
            new Set(proxyHostIds).size === proxyHostIds.length,
    )
    .describe(
        'Request body of a proxyHosts.table.column operation: the unique hosts of one table page that the grants of the app cover for the user.',
    )

const hostCell = z
    .strictObject({
        proxyHostId,
        status: z
            .strictObject({
                tone: z.enum([
                    'positive',
                    'negative',
                    'warning',
                    'neutral',
                    'paused',
                    'stale',
                ]),
                label: translatedLabel,
            })
            .optional()
            .describe(
                'A badge; each tone has a fixed platform icon and color.',
            ),
        text: text(120).optional(),
        time: timestamp.optional().describe('Shown in the locale of the user.'),
        measure: z
            .strictObject({
                value: z
                    .number()
                    .min(-1_000_000_000_000)
                    .max(1_000_000_000_000),
                unit: z.enum(['ms', 's', 'percent', 'count']),
            })
            .optional()
            .describe(
                'A number the platform formats for the locale of the user.',
            ),
    })
    .refine(
        (cell) =>
            cell.status !== undefined ||
            cell.text !== undefined ||
            cell.time !== undefined ||
            cell.measure !== undefined,
    )
    .describe(
        'One cell; it shows at least one of status, text, time and measure.',
    )

export const hostTableCellsResult = z
    .strictObject({
        cells: z.array(hostCell).max(100),
    })
    .refine(
        ({ cells }) =>
            new Set(cells.map(({ proxyHostId: id }) => id)).size ===
            cells.length,
    )
    .describe(
        'Response of a proxyHosts.table.column operation: at most one cell per requested host. A host without a cell shows no data.',
    )

export const uiExtensionSchemas = {
    UiExtensions: uiExtensions,
    HostTableCellsRequest: hostTableCellsRequest,
    HostTableCellsResult: hostTableCellsResult,
}
