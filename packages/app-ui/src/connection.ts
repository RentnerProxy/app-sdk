import {
    MUTATION_TYPE_INSERT_CHILD,
    MUTATION_TYPE_REMOVE_CHILD,
    MUTATION_TYPE_UPDATE_TEXT,
    NODE_TYPE_ELEMENT,
    ROOT_ID,
    UPDATE_PROPERTY_TYPE_ATTRIBUTE,
    UPDATE_PROPERTY_TYPE_EVENT_LISTENER,
    type RemoteConnection,
    type RemoteMutationRecord,
    type RemoteNodeSerialization,
} from '@remote-dom/core'
import { uiKitLimits } from '@rentnerproxy/app-contracts'
import { remoteMutationRecord } from '@rentnerproxy/app-contracts/schemas'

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

function isListener(value: unknown): value is Listener {
    return typeof value === 'function'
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

/**
 * The bridge side of Remote DOM. It turns Remote DOM's mutation records into the UI bridge's wire
 * records, keeps listener functions in the sandbox and sends only flags, and sends each task's
 * records as batches of at most the catalog's records per message. Every record is checked
 * against the contract first, so a property the platform would reject fails in the app, with
 * the element and property named, instead of retiring the frame.
 */
export function createRemoteUiConnection(
    send: (records: readonly WireRecord[]) => void,
) {
    const listeners = new Map<string, Map<string, Listener>>()
    // The sandbox's copy of the node IDs below each node, so removed subtrees drop their listeners.
    const children = new Map<string, string[]>([[ROOT_ID, []]])
    let queue: WireRecord[] = []
    let scheduled = false

    function flush() {
        scheduled = false
        const records = queue
        queue = []
        for (
            let start = 0;
            start < records.length;
            start += uiKitLimits.recordsPerMessage
        )
            send(records.slice(start, start + uiKitLimits.recordsPerMessage))
    }

    function listen(id: string, event: string, listener: unknown) {
        const events = listeners.get(id) ?? new Map<string, Listener>()
        if (isListener(listener)) {
            events.set(event, listener)
            listeners.set(id, events)
            return true
        }
        events.delete(event)
        if (events.size === 0) listeners.delete(id)
        return null
    }

    function forget(id: string) {
        listeners.delete(id)
        for (const child of children.get(id) ?? []) forget(child)
        children.delete(id)
    }

    function wireNode(node: RemoteNodeSerialization): WireNode {
        if (node.type !== NODE_TYPE_ELEMENT)
            return { id: node.id, type: node.type, data: node.data }
        const properties = Object.fromEntries(
            Object.entries(node.properties ?? {}).filter(
                ([, value]) => value !== undefined,
            ),
        )
        const flagged = Object.entries(node.eventListeners ?? {}).filter(
            ([event, listener]) => listen(node.id, event, listener) === true,
        )
        const nested = node.children.map(wireNode)
        children.set(
            node.id,
            nested.map((child) => child.id),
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
                          flagged.map(([event]) => [event, true as const]),
                      ),
                  }
                : {}),
            children: nested,
        }
    }

    function wireRecord(record: RemoteMutationRecord): WireRecord {
        switch (record[0]) {
            case MUTATION_TYPE_INSERT_CHILD: {
                const [, parent, node, index] = record
                const child = wireNode(node)
                const siblings = children.get(parent)
                if (!siblings) children.set(parent, [child.id])
                else siblings.splice(index, 0, child.id)
                return [MUTATION_TYPE_INSERT_CHILD, parent, child, index]
            }
            case MUTATION_TYPE_REMOVE_CHILD: {
                const [, parent, index] = record
                const [removed] = children.get(parent)?.splice(index, 1) ?? []
                if (removed !== undefined) forget(removed)
                return [MUTATION_TYPE_REMOVE_CHILD, parent, index]
            }
            case MUTATION_TYPE_UPDATE_TEXT:
                return [MUTATION_TYPE_UPDATE_TEXT, record[1], record[2]]
            default: {
                const [, id, name, value, kind = 1] = record
                if (kind === UPDATE_PROPERTY_TYPE_EVENT_LISTENER)
                    return [3, id, name, listen(id, name, value), kind]
                // An attribute or property that is no longer set reaches the platform as null.
                if (kind === UPDATE_PROPERTY_TYPE_ATTRIBUTE)
                    return [3, id, name, value ?? null, kind]
                return [3, id, name, value === undefined ? null : value, kind]
            }
        }
    }

    const connection: RemoteConnection = {
        mutate(records) {
            for (const record of records) {
                const wire = wireRecord(record)
                const checked = remoteMutationRecord.safeParse(wire)
                if (!checked.success)
                    throw new AppUiRenderError(
                        `The platform would reject ${describe(wire)}: ${checked.error.issues
                            .map(
                                (issue: {
                                    path: PropertyKey[]
                                    message: string
                                }) =>
                                    `${issue.path.map(String).join('.') || 'record'}: ${issue.message}`,
                            )
                            .join('; ')}`,
                    )
                queue.push(wire)
            }
            if (!scheduled && queue.length > 0) {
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
            return listeners.get(node)?.get(event)?.(detail)
        },
        /** Sends the records queued in this task at once, as the end of the task would. */
        flush,
    }
}
