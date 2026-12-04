import { useRef, useState } from 'react'

import type { AppFrameViewProps } from '@/features/AppUi/Types/app-frame-view.types.ts'
import type { AppUiPayload, AppUiResult } from '@/lib/AppUi/contract.ts'
import { appUiDevPreviewResult } from '@/features/AppUiDevPreview/validation.ts'
import type { PreviewConfig } from '../config.ts'

export async function previewCall(
    operationId: string,
    payload: AppUiPayload,
    signal: AbortSignal,
    requestId: string = crypto.randomUUID(),
    idempotencyKey: string = crypto.randomUUID(),
): Promise<AppUiResult> {
    try {
        const response = await fetch('/call', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
                requestId,
                operationId,
                idempotencyKey,
                payload,
            }),
            signal,
        })
        if (response.ok)
            return appUiDevPreviewResult.parse(await response.json())
    } catch {
        // The frame receives a bounded problem if the local mock transport fails.
    }
    return {
        ok: false,
        problem: {
            requestId,
            status: 503,
            code: 'unavailable',
            title: 'The local preview did not answer the operation',
            type: 'urn:rentnerproxy:problem:unavailable',
        },
    }
}

type FrameOptions = Pick<
    AppFrameViewProps,
    'slot' | 'hostActionId' | 'route'
> & { readonly hostId?: string }
type Confirm = {
    dialogId: string
    settle: (outcome: 'confirmed' | 'cancelled') => void
}

export default function usePreviewFrame(
    config: PreviewConfig,
    initial: FrameOptions,
) {
    const [nonce] = useState(() => crypto.randomUUID())
    const [route, setRoute] = useState(initial.route)
    const [disconnected, setDisconnected] = useState(false)
    const [confirmation, setConfirmation] = useState<Confirm>()
    const busy = useRef<Confirm | undefined>(undefined)
    const fragment = new URLSearchParams({ nonce })
    if (initial.slot) fragment.set('slot', initial.slot)
    if (initial.hostId) fragment.set('hostId', initial.hostId)

    function settle(outcome: 'confirmed' | 'cancelled') {
        const pending = busy.current
        busy.current = undefined
        setConfirmation(undefined)
        pending?.settle(outcome)
    }

    const frame: AppFrameViewProps = {
        app: config.app,
        source: { nonce, url: `${config.framePath}#${fragment}` },
        slot: initial.slot,
        hostActionId: initial.hostActionId,
        fill: initial.hostActionId !== undefined,
        route,
        theme: 'light',
        onNavigate: setRoute,
        onDisconnect: () => setDisconnected(true),
        onApiRequest: (
            { operationId, payload, requestId, idempotencyKey },
            signal,
        ) =>
            previewCall(
                operationId,
                payload,
                signal,
                requestId,
                idempotencyKey,
            ),
        onDialog: ({ dialogId }, resolve) => {
            if (busy.current) {
                resolve('cancelled')
                return
            }
            busy.current = { dialogId, settle: resolve }
            setConfirmation(busy.current)
        },
        onEnded: () => {
            if (busy.current) settle('cancelled')
        },
    }
    return { state: { frame, disconnected, confirmation }, handler: { settle } }
}
