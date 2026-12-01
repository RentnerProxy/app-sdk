import { RemoteMutationObserver } from '@remote-dom/core/elements'
import {
    parseProtocolDocument,
    type ProtocolDocument,
} from '@rentnerproxy/app-contracts'
import { uiToast } from '@rentnerproxy/app-contracts/schemas'

import { createRemoteUiConnection } from './connection.ts'
import { defineUiKitElements } from './elements.ts'
import { AppUiProblem, type AppUiContext, type AppUiToast } from './types.ts'
import {
    maxCallPayloadBytes,
    maxCallPayloadDepth,
    wireJsonBytes,
} from './wire.ts'

type BridgeMessage = ProtocolDocument<'UiBridgeMessage'>
type Binding = {
    readonly installId: string
    readonly installationGeneration: number
    readonly generation: number
}
type Session = {
    readonly port: MessagePort
    readonly binding: Binding
    readonly renderer: Renderer
}
type Renderer = {
    readonly dispatch: (node: string, event: string, detail: unknown) => void
    readonly stop: () => void
}
type Payload = Record<string, unknown>

export interface AppUiClientOptions {
    /**
     * The element whose UI kit children the platform draws. Without it the app renders into its
     * own frame, as before UI bridge 1.3.0.
     */
    readonly root?: Element
    /** The host window; tests and embedders pass their own. Defaults to `window.parent`. */
    readonly host?: {
        postMessage(
            message: unknown,
            targetOrigin: string,
            transfer: Transferable[],
        ): void
    }
    /** The nonce the host put into the frame URL fragment; read from `location.hash` by default. */
    readonly nonce?: string
}

export interface AppUiClient {
    /** The latest context from the platform, or undefined while no session is open. */
    readonly context: () => AppUiContext | undefined
    readonly subscribe: (listener: () => void) => () => void
    /**
     * Call an operation of the app through the platform, which checks the user's permissions on
     * every call. Invalid payloads reject with a `TypeError`, and platform problems
     * reject with an `AppUiProblem`.
     */
    readonly call: (operationId: string, payload?: Payload) => Promise<Payload>
    /** Ask the platform to show one of the dialogs the app declares; true when confirmed. */
    readonly confirm: (dialogId: string) => Promise<boolean>
    /** Ask the platform to open one of the routes the app declares. */
    readonly navigate: (route: string) => void
    /** Ask the platform for a toast. Invalid text or tone throws a `TypeError`. UI bridge 1.3.0. */
    readonly toast: (toast: AppUiToast) => void
    readonly close: () => void
}

const recordId = /^[a-z0-9][a-z0-9_-]{0,63}$/u
const callTimeoutMs = 15_000
const dialogTimeoutMs = 120_000

function randomId() {
    return Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) =>
        byte.toString(16).padStart(2, '0'),
    ).join('')
}

function read(data: unknown): BridgeMessage | undefined {
    try {
        return parseProtocolDocument('UiBridgeMessage', data)
    } catch {
        return undefined
    }
}

function unavailable(requestId: string) {
    return new AppUiProblem({
        requestId,
        status: 503,
        code: 'unavailable',
        title: 'The platform did not answer',
        type: 'urn:rentnerproxy:problem:unavailable',
    })
}

function wirePayload(payload: Payload): Payload {
    let copy: Payload
    try {
        copy = structuredClone(payload)
    } catch (cause) {
        throw new TypeError(
            'Invalid UI call payload: expected a plain JSON object.',
            { cause },
        )
    }
    if (
        copy === null ||
        typeof copy !== 'object' ||
        Array.isArray(copy) ||
        wireJsonBytes(copy, maxCallPayloadBytes, maxCallPayloadDepth) ===
            undefined
    )
        throw new TypeError(
            'Invalid UI call payload: use a plain JSON object with valid Unicode within the bridge limits and omit undefined fields.',
        )
    return copy
}

/**
 * Connect the app's frame to the platform through the UI bridge. With a `root`, the app renders
 * remotely: the platform keeps the frame hidden and draws the UI kit elements below `root` with
 * its own components; the elements are defined on connect. Each new session, such as after the
 * platform restored the frame, receives the whole tree again.
 */
export function connectAppUi(options: AppUiClientOptions = {}): AppUiClient {
    const { root } = options
    const listeners = new Set<() => void>()
    const pending = new Map<
        string,
        (message: BridgeMessage | undefined) => void
    >()
    const control = new MessageChannel()
    let session: Session | undefined
    let context: AppUiContext | undefined
    let closed = false

    if (root) defineUiKitElements()

    function changed(next: AppUiContext | undefined) {
        context = next
        for (const listener of listeners) listener()
    }

    function end() {
        session?.renderer.stop()
        session?.port.close()
        session = undefined
        for (const settle of pending.values()) settle(undefined)
        pending.clear()
        changed(undefined)
    }

    function post(message: Payload) {
        if (!session || closed) return false
        session.port.postMessage({ ...message, ...session.binding }, [])
        return true
    }

    // Observing sends the whole tree first, so every session starts from the current UI.
    function render(port: MessagePort, binding: Binding): Renderer {
        if (!root) return { dispatch: () => {}, stop: () => {} }
        const remote = createRemoteUiConnection((records) =>
            port.postMessage(
                { type: 'remote:mutate', ...binding, records },
                [],
            ),
        )
        const observer = new RemoteMutationObserver(remote.connection)
        observer.observe(root)
        return {
            dispatch: (node, event, detail) => {
                remote.dispatch(node, event, detail)
            },
            stop: () => observer.disconnect(),
        }
    }

    function receive(
        binding: Binding,
        port: MessagePort,
        { data, ports }: MessageEvent<unknown>,
    ) {
        for (const extra of ports) extra.close()
        const message = read(data)
        if (
            ports.length > 0 ||
            session?.port !== port ||
            !message ||
            !('installId' in message) ||
            message.installId !== binding.installId ||
            message.installationGeneration !== binding.installationGeneration ||
            message.generation !== binding.generation
        )
            return
        if (message.type === 'context') {
            const { theme, locale, route, ready, permissionKeys } = message
            changed({ theme, locale, route, ready, permissionKeys })
        } else if (
            message.type === 'apiResult' ||
            message.type === 'dialogResult'
        )
            pending.get(message.requestId)?.(message)
        else if (message.type === 'remote:event')
            session.renderer.dispatch(
                message.node,
                message.event,
                message.detail,
            )
    }

    function bootstrap({ data, ports }: MessageEvent<unknown>) {
        const message = read(data)
        const [port] = ports
        if (
            closed ||
            message?.type !== 'runtime:bootstrap' ||
            ports.length !== 1 ||
            !port ||
            (session !== undefined &&
                (message.installId !== session.binding.installId ||
                    message.installationGeneration <
                        session.binding.installationGeneration ||
                    message.generation <= session.binding.generation))
        ) {
            for (const extra of ports) extra.close()
            return
        }
        end()
        // A subscriber may close the client while end() reports that the context is gone.
        if (closed) {
            port.close()
            return
        }
        const { installId, installationGeneration, generation } = message
        const binding = { installId, installationGeneration, generation }
        port.addEventListener('message', (event: MessageEvent<unknown>) =>
            receive(binding, port, event),
        )
        port.start()
        port.postMessage(
            {
                type: 'connected',
                ...binding,
                rendering: root ? 'remote' : 'frame',
            },
            [],
        )
        session = { port, binding, renderer: render(port, binding) }
    }

    control.port1.addEventListener('message', bootstrap)
    control.port1.start()
    const nonce =
        options.nonce ??
        new URLSearchParams(window.location.hash.slice(1)).get('nonce')
    const host =
        options.host ?? (window.parent === window ? undefined : window.parent)
    if (host && nonce && /^[A-Za-z0-9_-]{1,128}$/u.test(nonce))
        // The frame is sandboxed, so its own origin is opaque; `location.origin` is the URL's origin.
        host.postMessage(
            { type: 'runtime:ready', nonce },
            window.location.origin,
            [control.port2],
        )
    else control.port2.close()

    function exchange(
        request: Payload & { type: 'apiRequest' | 'dialog'; requestId: string },
        timeoutMs: number,
    ): Promise<BridgeMessage | undefined> {
        const { requestId } = request
        return new Promise((resolve) => {
            const settle = (message: BridgeMessage | undefined) => {
                clearTimeout(timer)
                pending.delete(requestId)
                resolve(message)
            }
            const timer = setTimeout(() => settle(undefined), timeoutMs)
            pending.set(requestId, settle)
            if (!post(request)) settle(undefined)
        })
    }

    return {
        context: () => context,
        subscribe(listener) {
            listeners.add(listener)
            return () => {
                listeners.delete(listener)
            }
        },
        async call(operationId, payload = {}) {
            if (typeof operationId !== 'string' || !recordId.test(operationId))
                throw new TypeError('Invalid UI operation ID.')
            const requestId = randomId()
            const answer = await exchange(
                {
                    type: 'apiRequest',
                    operationId,
                    requestId,
                    idempotencyKey: randomId(),
                    payload: wirePayload(payload),
                },
                callTimeoutMs,
            )
            if (answer?.type !== 'apiResult') throw unavailable(requestId)
            if (answer.result.ok) return answer.result.payload
            throw new AppUiProblem(answer.result.problem)
        },
        async confirm(dialogId) {
            if (!recordId.test(dialogId)) return false
            const answer = await exchange(
                { type: 'dialog', dialogId, requestId: randomId() },
                dialogTimeoutMs,
            )
            return (
                answer?.type === 'dialogResult' &&
                answer.outcome === 'confirmed'
            )
        },
        navigate(route) {
            if (recordId.test(route)) post({ type: 'navigate', route })
        },
        toast(toast) {
            const parsed = uiToast.safeParse(toast)
            if (!parsed.success) {
                const issue = parsed.error.issues[0]
                const field = issue?.path.map(String).join('.')
                throw new TypeError(
                    `Invalid UI toast${field ? ' ' + field : ''}: ${issue?.message ?? 'Expected toast text and a valid tone.'}`,
                )
            }
            post({ type: 'toast', ...parsed.data })
        },
        close() {
            if (closed) return
            // Set first, so a subscriber that closes again while end() runs returns at once.
            closed = true
            end()
            control.port1.close()
        },
    }
}
