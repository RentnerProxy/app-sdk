import { useState } from 'react'

import type { AppUiHostAction, AppUiPage } from '@/lib/AppUi/contract.ts'
import type { PreviewConfig, PreviewHost } from '../config.ts'

export default function usePreviewLogic({ app }: PreviewConfig) {
    const [page, setPage] = useState(app.pages[0])
    const [action, setAction] = useState<{
        action: AppUiHostAction
        host: PreviewHost
        key: string
    }>()
    return {
        state: { page, action },
        handler: {
            selectPage: (nextPage: AppUiPage) => {
                setPage(nextPage)
            },
            openAction: (nextAction: AppUiHostAction, host: PreviewHost) => {
                setAction({
                    action: nextAction,
                    host,
                    key: crypto.randomUUID(),
                })
            },
            changeDialog: (open: boolean) => {
                if (!open) setAction(undefined)
            },
        },
    }
}
