import { afterAll, afterEach, describe, expect, test } from 'bun:test'
import { GlobalRegistrator } from '@happy-dom/global-registrator'

// Remote DOM's elements extend HTMLElement and MutationObserver, so the DOM must exist first.
const ownsDom = !GlobalRegistrator.isRegistered
const actEnvironment = Object.getOwnPropertyDescriptor(
    globalThis,
    'IS_REACT_ACT_ENVIRONMENT',
)
if (ownsDom) GlobalRegistrator.register({ url: 'https://app.test/' })
Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })

afterAll(async () => {
    if (actEnvironment) {
        Object.defineProperty(
            globalThis,
            'IS_REACT_ACT_ENVIRONMENT',
            actEnvironment,
        )
    } else {
        Reflect.deleteProperty(globalThis, 'IS_REACT_ACT_ENVIRONMENT')
    }
    if (ownsDom) await GlobalRegistrator.unregister()
})

const { act, createElement, useState } = await import('react')
const { remoteMutationRecord } = await import('../../contracts/v1/ui-kit.ts')
const {
    AppUiProblem,
    AppUiRenderError,
    connectAppUi,
    createRemoteUiConnection,
    defineUiKitElements,
} = await import('../../packages/app-ui/src/index.ts')
const { Badge, Button, Stack, Text, mountAppUi, useAppContext, useToast } =
    await import('../../packages/app-ui/src/react.ts')

type Message = Record<string, unknown>
const binding = {
    installId: 'reference-install',
    installationGeneration: 3,
    generation: 1,
}

/** A platform stand-in: it takes the ready port, bootstraps a session and records messages. */
function fakeHost() {
    const ready: { port?: MessagePort; message?: unknown } = {}
    const session = new MessageChannel()
    const received: Message[] = []
    session.port1.addEventListener(
        'message',
        ({ data }: MessageEvent<Message>) => {
            received.push(data)
        },
    )
    session.port1.start()
    return {
        host: {
            postMessage(
                message: unknown,
                _origin: string,
                ports?: Transferable[],
            ) {
                ready.message = message
                // happy-dom's MessagePort is another class than Bun's, so check the shape only.
                const [port] = ports ?? []
                if (port && 'postMessage' in port) ready.port = port
            },
        },
        ready,
        received,
        bootstrap() {
            ready.port?.postMessage(
                {
                    type: 'runtime:bootstrap',
                    bridgeVersion: '1.0.0',
                    ...binding,
                },
                [session.port2],
            )
        },
        send(message: Message) {
            session.port1.postMessage({ ...message, ...binding })
        },
        close() {
            session.port1.close()
        },
    }
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0))

/** Lets messages, microtask batches and React renders run; a few turns cover a round trip. */
async function settle() {
    await act(async () => {
        await tick()
        await tick()
        await tick()
        await tick()
        await tick()
    })
}

function records(received: Message[]) {
    return received
        .filter((message) => message.type === 'remote:mutate')
        .flatMap((message) => message.records as unknown[][])
}

function Counter() {
    const [count, setCount] = useState(0)
    const context = useAppContext()
    const toast = useToast()
    return createElement(
        Stack,
        { gap: 'sm' },
        createElement(Badge, {
            tone: count > 0 ? 'positive' : 'neutral',
            label: `Count ${count}`,
        }),
        createElement(Text, null, context?.locale ?? 'no context'),
        createElement(Button, {
            label: 'Add',
            onPress: () => {
                setCount((value) => value + 1)
                toast({ tone: 'success', text: 'Added' })
            },
        }),
    )
}

let cleanup: (() => void) | undefined
afterEach(async () => {
    await act(async () => cleanup?.())
    cleanup = undefined
    document.body.innerHTML = ''
})

describe('remote rendering through the UI bridge', () => {
    test('sends the tree after the handshake and round-trips events and context', async () => {
        const platform = fakeHost()
        const mounted = await act(async () =>
            mountAppUi(createElement(Counter), {
                host: platform.host,
                nonce: 'frame-nonce',
            }),
        )
        cleanup = () => {
            mounted.unmount()
            platform.close()
        }
        await settle()
        expect(platform.ready.message).toEqual({
            type: 'runtime:ready',
            nonce: 'frame-nonce',
        })

        platform.bootstrap()
        await settle()
        expect(platform.received[0]).toEqual({
            type: 'connected',
            ...binding,
            rendering: 'remote',
        })
        const [insert] = records(platform.received)
        expect(insert?.[0]).toBe(0)
        expect(insert?.[1]).toBe('~')
        const stack = insert?.[2] as { element: string; children: Message[] }
        expect(stack.element).toBe('ui-stack')
        const [badge, text, button] = stack.children
        expect(badge).toMatchObject({
            element: 'ui-badge',
            properties: { label: 'Count 0' },
        })
        expect(text).toMatchObject({
            element: 'ui-text',
            children: [{ type: 3, data: 'no context' }],
        })
        expect(button).toMatchObject({
            element: 'ui-button',
            properties: { label: 'Add' },
            eventListeners: { press: true },
        })
        // Every record the app sends passes the contract the platform checks.
        for (const record of records(platform.received))
            expect(remoteMutationRecord.safeParse(record).success).toBe(true)

        platform.send({
            type: 'context',
            theme: 'dark',
            locale: 'de-DE',
            route: 'overview',
            ready: true,
        })
        await settle()
        expect(mounted.client.context()).toMatchObject({
            locale: 'de-DE',
            theme: 'dark',
        })
        const textNode = (text?.children as Message[] | undefined)?.[0]
        expect(records(platform.received).at(-1)).toEqual([
            2,
            textNode?.id,
            'de-DE',
        ])

        const before = platform.received.length
        platform.send({
            type: 'remote:event',
            node: button?.id,
            event: 'press',
            detail: {},
        })
        await settle()
        const after = platform.received.slice(before)
        expect(after).toContainEqual({
            type: 'toast',
            ...binding,
            tone: 'success',
            text: 'Added',
        })
        const updates = records(after)
        expect(updates).toContainEqual([3, badge?.id, 'label', 'Count 1', 1])
        expect(updates).toContainEqual([3, badge?.id, 'tone', 'positive', 1])
        // A new handler on each render is no listener change for the platform.
        expect(updates.some((record) => record[4] === 3)).toBe(false)
    })

    test('stays closed when a subscriber closes it during teardown', async () => {
        const platform = fakeHost()
        const mounted = await act(async () =>
            mountAppUi(createElement(Counter), {
                host: platform.host,
                nonce: 'frame-nonce',
            }),
        )
        cleanup = () => {
            mounted.unmount()
            platform.close()
        }
        await settle()
        platform.bootstrap()
        await settle()
        const { client } = mounted
        client.subscribe(() => {
            if (!client.context()) client.close()
        })
        const next = new MessageChannel()
        const answers: unknown[] = []
        next.port1.addEventListener('message', ({ data }) => answers.push(data))
        next.port1.start()
        // A newer session ends the old one; the subscriber closes the client, so none starts.
        platform.ready.port?.postMessage(
            {
                type: 'runtime:bootstrap',
                bridgeVersion: '1.0.0',
                ...binding,
                generation: 2,
            },
            [next.port2],
        )
        await settle()
        expect(answers).toEqual([])
        expect(() => client.close()).not.toThrow()
        next.port1.close()
    })

    test('answers operations and dialogs through the platform', async () => {
        const platform = fakeHost()
        const mounted = await act(async () =>
            mountAppUi(createElement(Counter), {
                host: platform.host,
                nonce: 'frame-nonce',
            }),
        )
        cleanup = () => {
            mounted.unmount()
            platform.close()
        }
        await settle()
        platform.bootstrap()
        await settle()

        const answered = mounted.client.call('read-status', { hostId: 'a1' })
        await settle()
        const request = platform.received.find(
            (message) => message.type === 'apiRequest',
        )
        expect(request).toMatchObject({
            operationId: 'read-status',
            payload: { hostId: 'a1' },
        })
        platform.send({
            type: 'apiResult',
            requestId: request?.requestId,
            result: { ok: true, payload: { status: 'up' } },
        })
        expect(await answered).toEqual({ status: 'up' })

        const refused = mounted.client.call('write-policy')
        await settle()
        const second = platform.received.findLast(
            (message) => message.type === 'apiRequest',
        )
        platform.send({
            type: 'apiResult',
            requestId: second?.requestId,
            result: {
                ok: false,
                problem: {
                    requestId: second?.requestId,
                    status: 403,
                    code: 'forbidden',
                    title: 'Not allowed',
                    type: 'urn:rentnerproxy:problem:forbidden',
                },
            },
        })
        const error = await refused.catch((caught: unknown) => caught)
        expect(error).toBeInstanceOf(AppUiProblem)
        expect(error).toMatchObject({ status: 403, code: 'forbidden' })

        const confirmed = mounted.client.confirm('delete-policy')
        await settle()
        const dialog = platform.received.find(
            (message) => message.type === 'dialog',
        )
        platform.send({
            type: 'dialogResult',
            requestId: dialog?.requestId,
            outcome: 'confirmed',
        })
        expect(await confirmed).toBe(true)

        mounted.client.navigate('history')
        await settle()
        expect(platform.received.at(-1)).toEqual({
            type: 'navigate',
            ...binding,
            route: 'history',
        })
    })

    test('rejects invalid call payloads and toasts before sending them', async () => {
        const platform = fakeHost()
        const client = connectAppUi({
            host: platform.host,
            nonce: 'frame-nonce',
        })
        cleanup = () => {
            client.close()
            platform.close()
        }
        platform.bootstrap()
        await settle()

        await expect(
            client.call('save-policy', { hosts: [undefined] }),
        ).rejects.toThrow(/Invalid UI call payload/)
        await expect(
            client.call('save-policy', { host: undefined }),
        ).rejects.toThrow(/Invalid UI call payload/)
        await expect(
            client.call('save-policy', { body: '🛰'.repeat(262_144) }),
        ).rejects.toThrow(/bridge limits/)
        expect(() =>
            client.toast({ tone: 'info', text: 'a'.repeat(501) }),
        ).toThrow(/Invalid UI toast text/)
        expect(() =>
            client.toast({
                tone: 'info',
                heading: 'a'.repeat(121),
                text: 'Saved',
            }),
        ).toThrow(/Invalid UI toast heading/)
        expect(() =>
            client.toast({ tone: 'info', text: 'Line\nbreak' }),
        ).toThrow(/Invalid UI toast text/)
        await settle()
        expect(platform.received.map(({ type }) => type)).toEqual(['connected'])
        client.toast({ tone: 'info', text: '🛰'.repeat(500) })
        await settle()
        expect(platform.received.at(-1)).toMatchObject({
            type: 'toast',
            text: '🛰'.repeat(500),
        })
    })

    test('unavailable identifies the actual bridge request', async () => {
        const platform = fakeHost()
        const client = connectAppUi({
            host: platform.host,
            nonce: 'frame-nonce',
        })
        cleanup = () => {
            client.close()
            platform.close()
        }
        platform.bootstrap()
        await settle()
        const result = client
            .call('read-status')
            .catch((error: unknown) => error)
        await settle()
        const request = platform.received.find(
            ({ type }) => type === 'apiRequest',
        )
        expect(request?.requestId).toMatch(/^[a-f0-9]{32}$/u)
        client.close()
        expect(await result).toMatchObject({
            status: 503,
            code: 'unavailable',
            requestId: request?.requestId,
        })
    })
})

describe('remote UI connection', () => {
    test('names the element and property the platform would reject', () => {
        const remote = createRemoteUiConnection(() => {})
        expect(() =>
            remote.connection.mutate([
                [
                    0,
                    '~',
                    {
                        id: '1',
                        type: 1,
                        element: 'ui-badge',
                        properties: { tone: 'positive' },
                        children: [],
                    },
                    0,
                ],
            ]),
        ).toThrow(AppUiRenderError)
        expect(() =>
            remote.connection.mutate([
                [
                    0,
                    '~',
                    {
                        id: '2',
                        type: 1,
                        element: 'div',
                        properties: {},
                        children: [],
                    },
                    0,
                ],
            ]),
        ).toThrow(/<div> inserted into node ~/)
    })

    test('batches a task, splits large batches and forgets listeners of removed nodes', async () => {
        const sent: unknown[][] = []
        const remote = createRemoteUiConnection((batch) =>
            sent.push([...batch]),
        )
        const pressed: unknown[] = []
        remote.connection.mutate([
            [
                0,
                '~',
                {
                    id: '10',
                    type: 1,
                    element: 'ui-button',
                    properties: { label: 'Go', disabled: undefined },
                    eventListeners: {
                        press: (detail: unknown) => pressed.push(detail),
                    },
                    children: [],
                },
                0,
            ],
        ])
        remote.connection.mutate([[3, '10', 'label', 'Run', 1]])
        expect(sent).toHaveLength(0)
        await Promise.resolve()
        expect(sent).toEqual([
            [
                [
                    0,
                    '~',
                    {
                        id: '10',
                        type: 1,
                        element: 'ui-button',
                        properties: { label: 'Go' },
                        eventListeners: { press: true },
                        children: [],
                    },
                    0,
                ],
                [3, '10', 'label', 'Run', 1],
            ],
        ])

        remote.dispatch('10', 'press', {})
        expect(pressed).toEqual([{}])
        remote.connection.mutate([[1, '~', 0]])
        remote.dispatch('10', 'press', {})
        expect(pressed).toHaveLength(1)

        remote.connection.mutate([
            [
                0,
                '~',
                { id: '99', type: 1, element: 'ui-stack', children: [] },
                0,
            ],
        ])
        remote.flush()
        sent.length = 0
        remote.connection.mutate(
            Array.from(
                { length: 1001 },
                (_, index) =>
                    [
                        0,
                        '99',
                        { id: String(100 + index), type: 3, data: 'x' },
                        index,
                    ] as const,
            ),
        )
        remote.flush()
        expect(sent.map((batch) => batch.length)).toEqual([1000, 1])
    })

    test('rejects a whole batch and keeps the previous tree intact', async () => {
        const sent: unknown[][] = []
        const remote = createRemoteUiConnection((batch) =>
            sent.push([...batch]),
        )
        const badge = {
            id: '1',
            type: 1 as const,
            element: 'ui-badge',
            properties: { tone: 'positive', label: 'Up' },
            children: [],
        }
        expect(() =>
            remote.connection.mutate([
                [0, '~', badge, 0],
                [3, '1', 'tone', 'green', 1],
            ]),
        ).toThrow(/<ui-badge> does not accept this tone/)
        await Promise.resolve()
        expect(sent).toEqual([])
        // The rejected insertion left no node behind and can be sent in a later batch.
        remote.connection.mutate([[0, '~', badge, 0]])
        await Promise.resolve()
        expect(sent).toEqual([[[0, '~', badge, 0]]])

        expect(() =>
            remote.connection.mutate([[3, '1', 'label', null, 1]]),
        ).toThrow(/does not accept this label/)
        remote.connection.mutate([[3, '1', 'icon', 'activity', 1]])
        remote.connection.mutate([[3, '1', 'icon', null, 1]])
        expect(() =>
            remote.connection.mutate([
                [
                    0,
                    '~',
                    {
                        id: '2',
                        type: 1,
                        element: 'ui-text',
                        children: [{ ...badge, id: '3' }],
                    },
                    1,
                ],
            ]),
        ).toThrow(/<ui-text> does not hold <ui-badge>/)
        expect(() =>
            remote.connection.mutate([
                [
                    0,
                    '~',
                    {
                        ...badge,
                        id: '4',
                        eventListeners: { press: () => {} },
                    },
                    1,
                ],
            ]),
        ).toThrow(/<ui-badge> sends no press event/)
        expect(() =>
            remote.connection.mutate([[3, '1', 'slot', 'footer', 2]]),
        ).toThrow(/the root does not hold <ui-badge> there/)
    })

    test('rejects lone surrogates in both inserted and updated text', () => {
        const sent: unknown[][] = []
        const remote = createRemoteUiConnection((batch) => {
            sent.push([...batch])
        })
        expect(() =>
            remote.connection.mutate([
                [
                    0,
                    '~',
                    {
                        id: '1',
                        type: 1,
                        element: 'ui-text',
                        children: [{ id: '2', type: 3, data: '\ud800' }],
                    },
                    0,
                ],
            ]),
        ).toThrow(/valid Unicode/)
        const element = {
            id: '1',
            type: 1 as const,
            element: 'ui-text',
            children: [{ id: '2', type: 3 as const, data: '🛰' }],
        }
        remote.connection.mutate([[0, '~', element, 0]])
        remote.flush()
        expect(sent).toHaveLength(1)
        sent.length = 0
        expect(() =>
            remote.connection.mutate([
                [2, '2', 'Before'],
                [2, '2', '\udfff'],
                [2, '2', 'After'],
            ]),
        ).toThrow(/valid Unicode/)
        remote.flush()
        expect(sent).toEqual([])
        remote.connection.mutate([[2, '2', '🛰']])
        remote.flush()
        expect(sent).toEqual([[[2, '2', '🛰']]])
    })

    test('splits large Unicode updates by the serialized bridge byte limit', () => {
        const sent: unknown[][] = []
        const remote = createRemoteUiConnection((batch) => {
            sent.push([...batch])
        })
        remote.connection.mutate([
            [
                0,
                '~',
                {
                    id: '1',
                    type: 1,
                    element: 'ui-text',
                    children: [{ id: '2', type: 3, data: 'Initial' }],
                },
                0,
            ],
        ])
        remote.flush()
        sent.length = 0

        const update: [2, string, string] = [2, '2', '🛰'.repeat(10_000)]
        remote.connection.mutate(Array.from({ length: 106 }, () => update))
        remote.flush()
        expect(sent.map((batch) => batch.length)).toEqual([104, 2])
        for (const batch of sent) {
            const bytes = new TextEncoder().encode(JSON.stringify(batch))
            expect(bytes.length).toBeLessThanOrEqual(4 * 1_048_576)
        }
    })

    test('defines every UI kit element once, without event callbacks for properties like open', () => {
        defineUiKitElements()
        defineUiKitElements()
        const dialog = document.createElement('ui-dialog') as HTMLElement & {
            open?: unknown
        }
        dialog.open = false
        expect(dialog.open).toBe(false)
        expect(customElements.get('ui-status-strip')).toBeDefined()
    })
})
