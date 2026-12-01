import { z } from 'zod'
import { jsonValue } from './platform-api.ts'
import { recordId, timestamp } from './primitives.ts'
import { uiExtensionIcons } from './ui-extensions.ts'

/*
 * UI kit v1: the elements an app renders through Remote DOM (UI bridge 1.3.0 and newer). The app
 * sends element trees; the platform checks every element and property against this catalog and
 * draws its own components. Text is plain: the app localizes it with the locale of the context.
 */

/** Limits the platform enforces on remote trees and mutation batches. */
export const uiKitLimits = {
    recordsPerMessage: 1_000,
    nodes: 5_000,
    depth: 32,
    textLength: 10_000,
    listenerDetailBytes: 65_536,
} as const

const label = z
    .string()
    .regex(/^[^\p{Cc}\p{Cs}]{1,200}$/u)
    .describe(
        'One line of plain text: 1 to 200 characters without control characters.',
    )
const selectOptionLabel = z
    .string()
    .regex(/^[^\p{Cc}\p{Cs}]{1,253}$/u)
    .describe(
        'One line of plain text: 1 to 253 characters without control characters.',
    )
const prose = z
    .string()
    .regex(/^[^\p{Cc}\p{Cs}]{1,2000}$/u)
    .describe(
        'Plain text without control characters, at most 2,000 characters.',
    )
const name = z
    .string()
    .regex(/^[A-Za-z][A-Za-z0-9_]{0,63}$/)
    .describe(
        'A field name: an ASCII letter followed by up to 63 letters, digits and underscores.',
    )

export const uiTones = [
    'positive',
    'negative',
    'warning',
    'info',
    'neutral',
    'paused',
    'stale',
] as const
export const uiKitIcons = [
    ...uiExtensionIcons,
    'status-positive',
    'status-negative',
    'status-warning',
    'status-info',
    'status-unknown',
    'status-paused',
    'status-stale',
] as const
export const uiMeasureUnits = ['ms', 's', 'percent', 'count'] as const

const tone = z.enum(uiTones)
const icon = z.enum(uiKitIcons)
const unit = z.enum(uiMeasureUnits)
const finite = z.number().min(-1_000_000_000_000).max(1_000_000_000_000)
const gap = z.enum(['sm', 'md', 'lg'])
const details = z
    .array(z.strictObject({ label, value: label }))
    .max(8)
    .describe('Label and value pairs the platform shows in a tooltip.')
const fieldBase = {
    name,
    label,
    description: prose.optional(),
    help: prose.optional().describe('Shown in a tooltip next to the label.'),
    required: z.boolean().optional(),
    readonly: z.boolean().optional(),
    disabled: z.boolean().optional(),
    error: label.optional(),
}

function boundedText(maxLength: number, minLength = 0) {
    // JSON Schema length keywords count code points, unlike Zod's string length checks.
    return z
        .string()
        .refine(
            (value) => {
                let length = 0
                for (const _ of value) {
                    if (++length > maxLength) return false
                }
                return length >= minLength
            },
            { message: `Expected ${minLength} to ${maxLength} code points` },
        )
        .meta(minLength === 0 ? { maxLength } : { minLength, maxLength })
}

const selectOptionValue = boundedText(253, 1)

const properties = {
    'ui-stack': z.strictObject({
        gap: gap.optional(),
        direction: z.enum(['vertical', 'horizontal']).optional(),
        align: z.enum(['start', 'center', 'end', 'stretch']).optional(),
        wrap: z.boolean().optional(),
    }),
    'ui-grid': z.strictObject({
        columns: z.union([z.literal(1), z.literal(2), z.literal(3)]),
        gap: gap.optional(),
    }),
    'ui-card': z.strictObject({
        heading: label.optional(),
        description: prose.optional(),
        icon: icon.optional(),
    }),
    'ui-page-header': z.strictObject({
        eyebrow: label.optional(),
        heading: label,
        description: prose.optional(),
    }),
    'ui-nav': z.strictObject({
        label,
        value: recordId,
        items: z
            .array(z.strictObject({ route: recordId, label }))
            .min(1)
            .max(12),
    }),
    'ui-text': z.strictObject({
        tone: z.enum(['default', 'muted', 'positive', 'negative']).optional(),
        size: z.enum(['sm', 'md']).optional(),
        weight: z.enum(['regular', 'bold']).optional(),
        mono: z.boolean().optional(),
    }),
    'ui-time': z.strictObject({
        value: timestamp,
        format: z.enum(['datetime', 'date', 'time']).optional(),
    }),
    'ui-measure': z.strictObject({ value: finite, unit }),
    'ui-description-list': z.strictObject({
        columns: z.union([z.literal(1), z.literal(2)]).optional(),
    }),
    'ui-description-item': z.strictObject({
        label,
        mono: z.boolean().optional(),
    }),
    'ui-badge': z.strictObject({
        tone,
        label,
        icon: z.union([icon, z.literal('auto')]).optional(),
        httpStatus: z.number().int().min(100).max(599).optional(),
    }),
    'ui-alert': z.strictObject({
        tone: z.enum(['info', 'positive', 'warning', 'negative']),
        heading: label.optional(),
    }),
    'ui-state': z.strictObject({
        kind: z.enum(['loading', 'empty', 'error']),
        heading: label.optional(),
        description: prose.optional(),
    }),
    'ui-button': z.strictObject({
        label,
        variant: z.enum(['primary', 'secondary', 'ghost', 'danger']).optional(),
        icon: icon.optional(),
        disabled: z.boolean().optional(),
        pending: z.boolean().optional(),
        pendingLabel: label.optional(),
        type: z.enum(['button', 'submit']).optional(),
        form: recordId
            .optional()
            .describe('The id of the ui-form a submit button submits.'),
        confirm: z
            .strictObject({
                heading: label,
                description: prose,
                confirmLabel: label.optional(),
                destructive: z.boolean().optional(),
            })
            .optional()
            .describe(
                'The platform asks for confirmation before it sends press.',
            ),
    }),
    'ui-action-menu': z.strictObject({
        label,
        items: z
            .array(
                z.strictObject({
                    id: recordId,
                    label,
                    description: prose.optional(),
                    destructive: z.boolean().optional(),
                    disabled: z.boolean().optional(),
                }),
            )
            .min(1)
            .max(20),
    }),
    'ui-dialog': z.strictObject({
        heading: label,
        description: prose.optional(),
        size: z.enum(['sm', 'md', 'lg', 'xl']).optional(),
        height: z.enum(['default', 'tall']).optional(),
        open: z.boolean().optional(),
    }),
    'ui-tabs': z.strictObject({ label, value: recordId }),
    'ui-tab-panel': z.strictObject({
        value: recordId,
        label,
        invalid: z.boolean().optional(),
        disabled: z.boolean().optional(),
    }),
    'ui-form': z.strictObject({
        id: recordId,
        values: z
            .record(
                name,
                z.union([boundedText(10_000), finite, z.boolean(), z.null()]),
            )
            .describe(
                'The saved values; a new version resets the draft the platform holds.',
            ),
        version: boundedText(128, 1),
        readonly: z.boolean().optional(),
        pending: z.boolean().optional(),
        conflict: z.boolean().optional(),
    }),
    'ui-form-actions': z.strictObject({
        form: recordId,
        saveLabel: label,
        discardLabel: label,
        dirtyLabel: label,
        closeLabel: label.optional(),
    }),
    'ui-text-field': z.strictObject({
        ...fieldBase,
        value: boundedText(10_000).optional(),
        placeholder: label.optional(),
        kind: z.enum(['text', 'email', 'url', 'multiline']).optional(),
        minLength: z.number().int().min(0).max(10_000).optional(),
        maxLength: z.number().int().min(1).max(10_000).optional(),
    }),
    'ui-number-field': z.strictObject({
        ...fieldBase,
        value: finite.nullable().optional(),
        min: finite.optional(),
        max: finite.optional(),
        step: z.number().min(0.000001).max(1_000_000).optional(),
        unit: unit.optional(),
    }),
    'ui-toggle': z.strictObject({
        name,
        label,
        description: prose.optional(),
        checked: z.boolean().optional(),
        disabled: z.boolean().optional(),
    }),
    'ui-select': z.strictObject({
        ...fieldBase,
        value: boundedText(253).nullable().optional(),
        options: z
            .array(
                z.strictObject({
                    value: selectOptionValue,
                    label: selectOptionLabel,
                    description: prose.optional(),
                    disabled: z.boolean().optional(),
                    badge: z
                        .strictObject({ tone, icon: icon.optional() })
                        .optional(),
                }),
            )
            .max(250),
        placeholder: label.optional(),
        searchable: z.boolean().optional(),
        clearable: z.boolean().optional(),
    }),
    'ui-data-table': z.strictObject({
        heading: label.optional(),
        description: prose.optional(),
        columns: z
            .array(
                z.strictObject({
                    id: z
                        .string()
                        .regex(
                            /^(?!(?:actions|selection)$)[a-z0-9][a-z0-9_-]{0,63}$/,
                        )
                        .describe(
                            'A record ID other than the reserved actions and selection.',
                        ),
                    header: label,
                    kind: z.enum([
                        'text',
                        'mono',
                        'number',
                        'time',
                        'measure',
                        'badge',
                        'http-status',
                    ]),
                    sortable: z.boolean().optional(),
                    filter: z
                        .strictObject({
                            type: z.enum(['text', 'select', 'date-range']),
                            placeholder: label.optional(),
                            options: z
                                .array(
                                    z.strictObject({
                                        value: boundedText(200, 1),
                                        label,
                                    }),
                                )
                                .max(100)
                                .optional(),
                        })
                        .optional(),
                }),
            )
            .min(1)
            .max(16),
        rows: z
            .array(
                z.strictObject({
                    id: recordId,
                    cells: z.record(
                        recordId,
                        z.union([
                            boundedText(2_000),
                            finite,
                            z.null(),
                            z.strictObject({
                                badge: z.strictObject({
                                    tone,
                                    label,
                                    icon: icon.optional(),
                                }),
                            }),
                            z.strictObject({ time: timestamp }),
                            z.strictObject({
                                measure: z.strictObject({
                                    value: finite,
                                    unit,
                                }),
                            }),
                            z.strictObject({
                                httpStatus: z.number().int().min(100).max(599),
                            }),
                        ]),
                    ),
                }),
            )
            .max(1_000),
        mode: z.enum(['client', 'remote']).optional(),
        rowCount: z.number().int().min(0).max(1_000_000_000).optional(),
        initialSort: z
            .strictObject({ column: recordId, desc: z.boolean() })
            .optional(),
        pageSize: z
            .union([z.literal(5), z.literal(10), z.literal(20), z.literal(50)])
            .optional(),
        searchable: z.boolean().optional(),
        searchLabel: label.optional(),
        searchPlaceholder: label.optional(),
        emptyHeading: label.optional(),
        emptyDescription: prose.optional(),
        itemLabel: label.optional(),
        loading: z.boolean().optional(),
        rowActions: z
            .array(
                z.strictObject({
                    id: recordId,
                    label,
                    destructive: z.boolean().optional(),
                }),
            )
            .max(10)
            .optional(),
    }),
    'ui-time-series-chart': z.strictObject({
        label,
        description: prose.optional(),
        height: z.enum(['sm', 'md', 'lg']).optional(),
        unit,
        points: z
            .array(
                z.strictObject({
                    id: recordId,
                    time: timestamp,
                    value: finite.nullable(),
                    tone: tone.optional(),
                    details: details.optional(),
                }),
            )
            .max(1_000),
    }),
    'ui-status-strip': z.strictObject({
        label,
        slots: z.number().int().min(1).max(100).optional(),
        emptyLabel: label,
        items: z
            .array(
                z.strictObject({
                    id: recordId,
                    tone,
                    time: timestamp,
                    label,
                    details: details.optional(),
                }),
            )
            .max(100)
            .describe(
                'Ordered from oldest to newest; the platform pads the strip with empty slots.',
            ),
    }),
}

export type UiKitElement = keyof typeof properties
export const uiKitElements = Object.keys(properties).filter(
    (key): key is UiKitElement => Object.hasOwn(properties, key),
)

export const uiKitEvents = [
    'press',
    'select',
    'navigate',
    'close',
    'change',
    'blur',
    'submit',
    'query',
    'action',
] as const

const inline = ['ui-text', 'ui-time', 'ui-measure', 'ui-badge'] as const
const fields = [
    'ui-text-field',
    'ui-number-field',
    'ui-toggle',
    'ui-select',
] as const

/**
 * How each element nests: the child elements it accepts (`any`, `none`, a list, or `text` for text
 * only), whether text may sit beside listed children, the events it sends and the slots its
 * children may name. A child without a slot is part of the main content; comments are ignored.
 */
export const uiKitCatalog: {
    [Element in UiKitElement]: {
        properties: (typeof properties)[Element]
        events: readonly (typeof uiKitEvents)[number][]
        children: 'any' | 'text' | 'none' | readonly UiKitElement[]
        text?: true
        slots?: Readonly<Record<string, readonly UiKitElement[]>>
    }
} = {
    'ui-stack': {
        properties: properties['ui-stack'],
        events: [],
        children: 'any',
    },
    'ui-grid': {
        properties: properties['ui-grid'],
        events: [],
        children: 'any',
    },
    'ui-card': {
        properties: properties['ui-card'],
        events: [],
        children: 'any',
    },
    'ui-page-header': {
        properties: properties['ui-page-header'],
        events: [],
        children: 'none',
        slots: { actions: ['ui-button', 'ui-action-menu'] },
    },
    'ui-nav': {
        properties: properties['ui-nav'],
        events: ['navigate'],
        children: 'none',
    },
    'ui-text': {
        properties: properties['ui-text'],
        events: [],
        children: 'text',
    },
    'ui-time': {
        properties: properties['ui-time'],
        events: [],
        children: 'none',
    },
    'ui-measure': {
        properties: properties['ui-measure'],
        events: [],
        children: 'none',
    },
    'ui-description-list': {
        properties: properties['ui-description-list'],
        events: [],
        children: ['ui-description-item'],
    },
    'ui-description-item': {
        properties: properties['ui-description-item'],
        events: [],
        children: inline,
        text: true,
    },
    'ui-badge': {
        properties: properties['ui-badge'],
        events: [],
        children: 'none',
    },
    'ui-alert': {
        properties: properties['ui-alert'],
        events: [],
        children: [...inline, 'ui-button'],
        text: true,
    },
    'ui-state': {
        properties: properties['ui-state'],
        events: [],
        children: ['ui-button'],
    },
    'ui-button': {
        properties: properties['ui-button'],
        events: ['press'],
        children: 'none',
    },
    'ui-action-menu': {
        properties: properties['ui-action-menu'],
        events: ['select'],
        children: 'none',
    },
    'ui-dialog': {
        properties: properties['ui-dialog'],
        events: ['close'],
        children: 'any',
        slots: {
            navigation: ['ui-tabs'],
            footer: ['ui-button', 'ui-form-actions', 'ui-text'],
        },
    },
    'ui-tabs': {
        properties: properties['ui-tabs'],
        events: ['change'],
        children: ['ui-tab-panel'],
    },
    'ui-tab-panel': {
        properties: properties['ui-tab-panel'],
        events: [],
        children: 'any',
    },
    'ui-form': {
        properties: properties['ui-form'],
        events: ['submit', 'change'],
        children: 'any',
    },
    'ui-form-actions': {
        properties: properties['ui-form-actions'],
        events: ['close'],
        children: 'none',
    },
    'ui-text-field': {
        properties: properties['ui-text-field'],
        events: ['change', 'blur'],
        children: 'none',
    },
    'ui-number-field': {
        properties: properties['ui-number-field'],
        events: ['change', 'blur'],
        children: 'none',
    },
    'ui-toggle': {
        properties: properties['ui-toggle'],
        events: ['change'],
        children: 'none',
    },
    'ui-select': {
        properties: properties['ui-select'],
        events: ['change'],
        children: 'none',
    },
    'ui-data-table': {
        properties: properties['ui-data-table'],
        events: ['query', 'action'],
        children: 'none',
        slots: { toolbar: ['ui-button', ...fields] },
    },
    'ui-time-series-chart': {
        properties: properties['ui-time-series-chart'],
        events: [],
        children: 'none',
    },
    'ui-status-strip': {
        properties: properties['ui-status-strip'],
        events: [],
        children: 'none',
    },
}

/**
 * Whether a parent element, or the root when parent is null, accepts a child element or text,
 * optionally in a named slot. The root holds elements only; slots hold only listed elements.
 */
export function uiKitAccepts(
    parent: UiKitElement | null,
    child: UiKitElement | 'text',
    slot?: string,
): boolean {
    if (parent === null) return child !== 'text' && slot === undefined
    const entry = uiKitCatalog[parent]
    if (slot !== undefined) {
        const slots = entry.slots
        return (
            child !== 'text' &&
            slots !== undefined &&
            Object.hasOwn(slots, slot) &&
            (slots[slot]?.includes(child) ?? false)
        )
    }
    if (child === 'text')
        return (
            entry.children === 'any' ||
            entry.children === 'text' ||
            entry.text === true
        )
    if (entry.children === 'any') return true
    if (entry.children === 'text' || entry.children === 'none') return false
    return entry.children.includes(child)
}

/** Check one element's properties against the catalog. */
export function parseUiKitProperties(element: UiKitElement, value: unknown) {
    return z.safeParse(uiKitCatalog[element].properties, value)
}

export const remoteNodeId = z
    .string()
    .regex(/^(?:~|0|[1-9][0-9]{0,11})$/)
    .describe('A Remote DOM node ID; ~ is the root.')
const textData = boundedText(uiKitLimits.textLength).refine(
    (value) => !/\p{Cs}/u.test(value),
    { message: 'Text must contain only Unicode scalar values' },
)

const remoteText = z.strictObject({
    id: remoteNodeId,
    type: z.literal(3),
    data: textData,
})
const remoteComment = z.strictObject({
    id: remoteNodeId,
    type: z.literal(8),
    data: textData,
})
const slotName = z.string().regex(/^[a-z][a-z-]{0,31}$/)

function remoteElement<Element extends UiKitElement>(element: Element) {
    return z.strictObject({
        id: remoteNodeId,
        type: z.literal(1),
        element: z.literal(element),
        // Omitting properties only works for an element whose properties are all optional.
        properties: z.safeParse(uiKitCatalog[element].properties, {}).success
            ? uiKitCatalog[element].properties.optional()
            : uiKitCatalog[element].properties,
        attributes: z
            .strictObject({ slot: slotName.optional() })
            .optional()
            .describe(
                'Only the slot attribute, which places a child in a named slot of its parent.',
            ),
        eventListeners: z
            .partialRecord(z.enum(uiKitEvents), z.literal(true))
            .optional()
            .describe(
                'The events the app listens to; the SDK runtime keeps the functions.',
            ),
        get children() {
            return z.array(remoteNode).max(uiKitLimits.nodes)
        },
    })
}

const [firstElementNode, ...otherElementNodes] = uiKitElements.map((element) =>
    remoteElement(element),
)
if (!firstElementNode) throw new Error('The UI kit declares no elements.')

export const remoteNode: z.ZodType = z.lazy(() =>
    z.union([
        z.discriminatedUnion('element', [
            firstElementNode,
            ...otherElementNodes,
        ]),
        remoteText,
        remoteComment,
    ]),
)

export const remoteMutationRecord = z
    .union([
        z.tuple([
            z.literal(0),
            remoteNodeId,
            remoteNode,
            z.number().int().min(0).max(uiKitLimits.nodes),
        ]),
        z.tuple([
            z.literal(1),
            remoteNodeId,
            z.number().int().min(0).max(uiKitLimits.nodes),
        ]),
        z.tuple([z.literal(2), remoteNodeId, textData]),
        z.tuple([
            z.literal(3),
            remoteNodeId,
            z.string().regex(/^[a-z][A-Za-z0-9-]{0,63}$/),
            jsonValue,
            z.union([z.literal(1), z.literal(2), z.literal(3)]).optional(),
        ]),
    ])
    .describe(
        'A Remote DOM 1.12 mutation record: insert a child at an index, remove the child at an index, update text, or update a property (1), the slot attribute (2) or an event listener flag (3, true or null). The platform checks each element and property against the UI kit catalog and the tree limits before it applies the batch.',
    )

/** The JSON Schema name of an element's properties, such as UiKitDataTableProperties. */
export function uiKitPropertiesName(element: UiKitElement) {
    return (
        'UiKit' +
        element
            .slice(3)
            .split('-')
            .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
            .join('') +
        'Properties'
    )
}

export const uiKitSchemas = {
    RemoteNode: remoteNode,
    RemoteMutationRecord: remoteMutationRecord,
}

/** The properties of each element as named JSON Schema definitions, outside the protocol registry. */
export const uiKitPropertySchemas: Record<string, z.ZodType> =
    Object.fromEntries(
        uiKitElements.map((element) => [
            uiKitPropertiesName(element),
            properties[element],
        ]),
    )
