import {
    MUTATION_TYPE_INSERT_CHILD,
    MUTATION_TYPE_REMOVE_CHILD,
    MUTATION_TYPE_UPDATE_TEXT,
    NODE_TYPE_ELEMENT,
    NODE_TYPE_TEXT,
    ROOT_ID,
    UPDATE_PROPERTY_TYPE_ATTRIBUTE,
    UPDATE_PROPERTY_TYPE_EVENT_LISTENER,
    type RemoteConnection,
    type RemoteMutationRecord,
    type RemoteNodeSerialization,
} from '@remote-dom/core'
import {
    parseUiKitProperties,
    uiKitAccepts,
    uiKitCatalog,
    uiKitElements,
    uiKitLimits,
    type UiKitElement,
} from '@rentnerproxy/app-contracts'
import { remoteMutationRecord } from '@rentnerproxy/app-contracts/schemas'
import { maxRemoteBatchBytes, wireJsonBytes } from './wire.ts'

type Listener = (detail: unknown) => unknown
type WireNode =
    | {
          id: string
          type: 1
          element: string
          properties: Record<string, unknown>
          attributes?: { slot: string }
          eventListeners?: Record<string, true>
          children: WireNode[]
      }
    | { id: string; type: 3 | 8; data: string }
export type WireRecord =
    | [0, string, WireNode, number]
    | [1, string, number]
    | [2, string, string]
    | [3, string, string, unknown, 1 | 2 | 3]

// The sandbox's copy of the tree the platform holds: enough to apply the catalog's rules locally.
type NodeState =
    | {
          readonly kind: 'element'
          readonly element: UiKitElement | null
          readonly properties: Readonly<Record<string, unknown>>
          readonly slot: string | undefined
          readonly children: readonly string[]
      }
    | { readonly kind: 'text' | 'comment' }
type Registration = readonly [id: string, event: string, listener: Listener]
type Tree = {
    readonly listeners: Map<string, Map<string, Listener>>
    readonly nodes: Map<string, NodeState>
    readonly parents: Map<string, string>
}
type CheckedRecord = { wire: WireRecord; bytes: number }

// Each tree layer nests a node and its children array, with room for record properties.
const maxRemoteBatchDepth = 2 * uiKitLimits.depth + 16

function isListener(value: unknown): value is Listener {
    return typeof value === 'function'
}

function isUiKitElement(name: string): name is UiKitElement {
    return uiKitElements.some((element) => element === name)
}

export class AppUiRenderError extends Error {
    constructor(message: string, options?: ErrorOptions) {
        super(message, options)
        this.name = 'AppUiRenderError'
    }
}

function describe(record: WireRecord) {
    if (record[0] === MUTATION_TYPE_INSERT_CHILD) {
        const node = record[2]
        return node.type === NODE_TYPE_ELEMENT
            ? `<${node.element}> inserted into node ${record[1]}`
            : `text inserted into node ${record[1]}`
    }
    if (record[0] === MUTATION_TYPE_REMOVE_CHILD)
        return `a child removed from node ${record[1]}`
    if (record[0] === MUTATION_TYPE_UPDATE_TEXT)
        return `text of node ${record[1]}`
    return `${record[2]} of node ${record[1]}`
}

function reject(record: WireRecord, reason: string): never {
    throw new AppUiRenderError(
        `The platform would reject ${describe(record)}: ${reason}`,
    )
}

function wireNode(
    node: RemoteNodeSerialization,
    registrations: Registration[],
    level = 1,
): WireNode {
    if (level > uiKitLimits.depth)
        throw new AppUiRenderError(
            `The platform would reject a tree deeper than ${uiKitLimits.depth}`,
        )
    if (node.type !== NODE_TYPE_ELEMENT)
        return { id: node.id, type: node.type, data: node.data }
    const properties = Object.fromEntries(
        Object.entries(node.properties ?? {}).filter(
            ([, value]) => value !== undefined,
        ),
    )
    const flagged = Object.entries(node.eventListeners ?? {}).flatMap(
        ([event, listener]) => {
            if (!isListener(listener)) return []
            registrations.push([node.id, event, listener])
            return [event]
        },
    )
    const slot = node.attributes?.slot
    return {
        id: node.id,
        type: NODE_TYPE_ELEMENT,
        element: node.element,
        properties,
        ...(slot ? { attributes: { slot } } : {}),
        ...(flagged.length > 0
            ? {
                  eventListeners: Object.fromEntries(
                      flagged.map((event) => [event, true as const]),
                  ),
              }
            : {}),
        children: node.children.map((child) =>
            wireNode(child, registrations, level + 1),
        ),
    }
}

function wireRecord(
    record: RemoteMutationRecord,
    registrations: Registration[],
): WireRecord {
    switch (record[0]) {
        case MUTATION_TYPE_INSERT_CHILD:
            return [
                MUTATION_TYPE_INSERT_CHILD,
                record[1],
                wireNode(record[2], registrations),
                record[3],
            ]
        case MUTATION_TYPE_REMOVE_CHILD:
            return [MUTATION_TYPE_REMOVE_CHILD, record[1], record[2]]
        case MUTATION_TYPE_UPDATE_TEXT:
            return [MUTATION_TYPE_UPDATE_TEXT, record[1], record[2]]
        default: {
            const [, id, name, value, kind = 1] = record
            if (kind === UPDATE_PROPERTY_TYPE_EVENT_LISTENER) {
                if (isListener(value)) registrations.push([id, name, value])
                return [3, id, name, isListener(value) ? true : null, kind]
            }
            // An attribute or property that is no longer set reaches the platform as null.
            return [3, id, name, value ?? null, kind]
        }
    }
}

function label(element: UiKitElement | null) {
    return element ? `<${element}>` : 'the root'
}

/**
 * The bridge side of Remote DOM. It turns Remote DOM's mutation records into the UI bridge's wire
 * records, keeps listener functions in the sandbox and sends only flags, and sends each task's
 * records in messages within the platform's wire limits. All records from a mutation pass the
 * contract and the rules the platform applies to its tree before any is queued: allowed children and slots, each
 * element's properties after the update, its events, the depth and the node count. A record the
 * platform would reject throws an `AppUiRenderError` in the app instead of retiring the frame.
 */
export function createRemoteUiConnection(
    send: (records: readonly WireRecord[]) => void,
) {
    let currentTree: Tree = {
        listeners: new Map(),
        nodes: new Map([
            [
                ROOT_ID,
                {
                    kind: 'element',
                    element: null,
                    properties: {},
                    slot: undefined,
                    children: [],
                },
            ],
        ]),
        parents: new Map(),
    }
    let queue: CheckedRecord[] = []
    let scheduled = false

    function flush() {
        scheduled = false
        const records = queue
        queue = []
        let batch: WireRecord[] = []
        let bytes = 2
        for (const record of records) {
            if (
                batch.length === uiKitLimits.recordsPerMessage ||
                bytes + Number(batch.length > 0) + record.bytes >
                    maxRemoteBatchBytes
            ) {
                send(batch)
                batch = []
                bytes = 2
            }
            bytes += Number(batch.length > 0) + record.bytes
            batch.push(record.wire)
        }
        if (batch.length > 0) send(batch)
    }

    function listen(tree: Tree, id: string, event: string, listener: unknown) {
        const { listeners } = tree
        const events = new Map(listeners.get(id))
        if (isListener(listener)) {
            events.set(event, listener)
            listeners.set(id, events)
            return
        }
        events.delete(event)
        if (events.size === 0) listeners.delete(id)
        else listeners.set(id, events)
    }

    function forget(tree: Tree, id: string) {
        const { nodes, parents, listeners } = tree
        const state = nodes.get(id)
        listeners.delete(id)
        nodes.delete(id)
        parents.delete(id)
        if (state?.kind === 'element')
            for (const child of state.children) forget(tree, child)
    }

    function depth(parents: Tree['parents'], id: string) {
        let levels = 0
        for (
            let current = parents.get(id);
            current;
            current = parents.get(current)
        )
            levels += 1
        return levels
    }

    // Checks and stores each node of an inserted subtree in the draft.
    function admit(
        tree: Tree,
        record: WireRecord,
        parent: NodeState & { kind: 'element' },
        node: WireNode,
        level: number,
        parentId: string,
    ) {
        const { nodes, parents } = tree
        if (level > uiKitLimits.depth)
            reject(record, `the tree is deeper than ${uiKitLimits.depth}`)
        if (nodes.has(node.id)) reject(record, `node ${node.id} exists`)
        if (nodes.size - 1 >= uiKitLimits.nodes)
            reject(record, `the tree has more than ${uiKitLimits.nodes} nodes`)
        if (node.type !== NODE_TYPE_ELEMENT) {
            if (
                node.type === NODE_TYPE_TEXT &&
                !uiKitAccepts(parent.element, 'text')
            )
                reject(record, `${label(parent.element)} holds no text`)
            nodes.set(node.id, {
                kind: node.type === NODE_TYPE_TEXT ? 'text' : 'comment',
            })
            parents.set(node.id, parentId)
            return
        }
        if (!isUiKitElement(node.element))
            reject(record, `<${node.element}> is no UI kit element`)
        const slot = node.attributes?.slot
        if (!uiKitAccepts(parent.element, node.element, slot))
            reject(
                record,
                `${label(parent.element)} does not hold <${node.element}>${slot ? ` in slot ${slot}` : ''}`,
            )
        const events = uiKitCatalog[node.element].events
        for (const event of Object.keys(node.eventListeners ?? {}))
            if (!events.some((known) => known === event))
                reject(record, `<${node.element}> sends no ${event} event`)
        const state: NodeState = {
            kind: 'element',
            element: node.element,
            properties: node.properties,
            slot,
            children: node.children.map((child) => child.id),
        }
        nodes.set(node.id, state)
        parents.set(node.id, parentId)
        for (const child of node.children)
            admit(tree, record, state, child, level + 1, node.id)
    }

    function elementAt(nodes: Tree['nodes'], record: WireRecord, id: string) {
        const state = nodes.get(id)
        if (state?.kind !== 'element' || state.element === null)
            reject(record, `node ${id} is no UI kit element`)
        return { ...state, element: state.element }
    }

    // Apply one checked record to the batch's draft tree.
    function apply(tree: Tree, record: WireRecord) {
        const { nodes, parents } = tree
        switch (record[0]) {
            case MUTATION_TYPE_INSERT_CHILD: {
                const [, parentId, node, index] = record
                const parent = nodes.get(parentId)
                if (parent?.kind !== 'element')
                    reject(record, `node ${parentId} holds no children`)
                if (index > parent.children.length)
                    reject(record, `index ${index} is past the end`)
                admit(
                    tree,
                    record,
                    parent,
                    node,
                    depth(parents, parentId) + 1,
                    parentId,
                )
                const children = parent.children.toSpliced(index, 0, node.id)
                nodes.set(parentId, { ...parent, children })
                return
            }
            case MUTATION_TYPE_REMOVE_CHILD: {
                const [, parentId, index] = record
                const parent = nodes.get(parentId)
                const removed =
                    parent?.kind === 'element'
                        ? parent.children[index]
                        : undefined
                if (parent?.kind !== 'element' || removed === undefined)
                    reject(record, `node ${parentId} has no child ${index}`)
                const children = parent.children.toSpliced(index, 1)
                nodes.set(parentId, { ...parent, children })
                forget(tree, removed)
                return
            }
            case MUTATION_TYPE_UPDATE_TEXT: {
                const state = nodes.get(record[1])
                if (state?.kind !== 'text' && state?.kind !== 'comment')
                    reject(record, `node ${record[1]} is no text`)
                return
            }
            default: {
                const [, id, name, value, kind] = record
                const target = elementAt(nodes, record, id)
                if (kind === UPDATE_PROPERTY_TYPE_EVENT_LISTENER) {
                    if (
                        !uiKitCatalog[target.element].events.some(
                            (event) => event === name,
                        )
                    )
                        reject(
                            record,
                            `<${target.element}> sends no ${name} event`,
                        )
                    return
                }
                if (kind === UPDATE_PROPERTY_TYPE_ATTRIBUTE) {
                    if (value !== null && typeof value !== 'string')
                        reject(record, 'a slot is a name or null')
                    const slot = value ?? undefined
                    const parent = nodes.get(parents.get(id) ?? '')
                    const parentElement =
                        parent?.kind === 'element' ? parent.element : null
                    if (
                        name !== 'slot' ||
                        !uiKitAccepts(parentElement, target.element, slot)
                    )
                        reject(
                            record,
                            `${label(parentElement)} does not hold <${target.element}> there`,
                        )
                    nodes.set(id, { ...target, slot })
                    return
                }
                // Null clears a property, unless the element accepts null for it, as on the platform.
                const assigned = { ...target.properties, [name]: value }
                if (parseUiKitProperties(target.element, assigned).success) {
                    nodes.set(id, { ...target, properties: assigned })
                    return
                }
                const cleared = Object.fromEntries(
                    Object.entries(target.properties).filter(
                        ([key]) => key !== name,
                    ),
                )
                const result = parseUiKitProperties(target.element, cleared)
                if (value !== null || !result.success)
                    reject(
                        record,
                        `<${target.element}> does not accept this ${name}`,
                    )
                nodes.set(id, { ...target, properties: cleared })
            }
        }
    }

    const connection: RemoteConnection = {
        mutate(records) {
            if (records.length === 0) return
            const draft: Tree = {
                listeners: new Map(currentTree.listeners),
                nodes: new Map(currentTree.nodes),
                parents: new Map(currentTree.parents),
            }
            const accepted: CheckedRecord[] = []
            for (const record of records) {
                const registrations: Registration[] = []
                const unsigned = wireRecord(record, registrations)
                let wire: WireRecord
                try {
                    // Property values can be mutable. Queue the exact snapshot we checked.
                    wire = structuredClone(unsigned)
                } catch {
                    reject(
                        unsigned,
                        'record must contain only serializable wire JSON',
                    )
                }
                // Account for the enclosing array when measuring this record.
                const bytes = wireJsonBytes(
                    wire,
                    maxRemoteBatchBytes - 2,
                    maxRemoteBatchDepth - 1,
                )
                if (bytes === undefined)
                    reject(
                        wire,
                        'record must contain valid Unicode and fit the wire JSON limits',
                    )
                const checked = remoteMutationRecord.safeParse(wire)
                if (!checked.success)
                    reject(
                        wire,
                        checked.error.issues
                            .map(
                                (issue: {
                                    path: PropertyKey[]
                                    message: string
                                }) =>
                                    `${issue.path.map(String).join('.') || 'record'}: ${issue.message}`,
                            )
                            .join('; '),
                    )
                apply(draft, wire)
                for (const [id, event, listener] of registrations)
                    listen(draft, id, event, listener)
                if (wire[0] === 3 && wire[4] === 3 && wire[3] === null)
                    listen(draft, wire[1], wire[2], undefined)
                accepted.push({ wire, bytes })
            }
            currentTree = draft
            for (const record of accepted) queue.push(record)
            if (!scheduled) {
                scheduled = true
                queueMicrotask(flush)
            }
        },
        call() {
            throw new AppUiRenderError('UI kit elements have no methods.')
        },
    }

    return {
        connection,
        /** Calls the listener of a node for an event the platform reported. */
        dispatch(node: string, event: string, detail: unknown) {
            return currentTree.listeners.get(node)?.get(event)?.(detail)
        },
        /** Sends the records queued in this task at once, as the end of the task would. */
        flush,
    }
}
