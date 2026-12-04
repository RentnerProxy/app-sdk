import { useEffect, useMemo, useState } from 'react'

import { appUiMeasureFormats } from '@/features/AppUi/appUiPresentation.ts'
import type { AppHostCellView } from '@/features/AppUi/Types/app-host-table.types.ts'
import type { AppUiHostCell } from '@/lib/AppUi/contract.ts'
import { parseHostCells } from '@/lib/AppUi/extensions.ts'
import { nativeText } from '@/lib/AppUi/native-presentation.ts'
import useTranslationStore from '@/shared/Language/Hooks/useTranslationStore.ts'
import type { PreviewConfig } from '../config.ts'
import { previewCall } from './usePreviewFrame.ts'

export default function useMockHostTable({
    app,
    hosts,
    columnOperations,
}: PreviewConfig) {
    const { locale } = useTranslationStore()
    const [columns, setColumns] =
        useState<Map<string, Record<string, AppUiHostCell> | null>>()
    useEffect(() => {
        if (hosts.length === 0 || app.hostColumns.length === 0) return undefined
        const abort = new AbortController()
        const ids = hosts.map(({ id }) => id)
        const requested = new Set(ids)
        const reads = app.hostColumns.map(async ({ id }) => {
            const operation = columnOperations.get(id)
            if (!operation) return [id, null] as const
            const result = await previewCall(
                operation,
                { proxyHostIds: ids },
                abort.signal,
            )
            const cells =
                result.ok && Array.isArray(result.payload.cells)
                    ? parseHostCells(result.payload.cells, requested)
                    : null
            return [id, cells] as const
        })
        const load = async () => {
            const answers = await Promise.all(reads)
            if (!abort.signal.aborted) setColumns(new Map(answers))
        }
        void load()
        return () => abort.abort()
    }, [app.hostColumns, columnOperations, hosts])

    const timeFormatter = useMemo(
        () =>
            new Intl.DateTimeFormat(locale, {
                dateStyle: 'short',
                timeStyle: 'medium',
            }),
        [locale],
    )

    return {
        cell(columnId: string, hostId: string): AppHostCellView {
            if (!columns) return { state: 'loading' }
            const cells = columns.get(columnId)
            if (!cells) return { state: 'unavailable' }
            const value = cells[hostId]
            if (!value) return { state: 'noData' }
            const { status, text, time, measure } = value
            return {
                state: 'value',
                ...(status && {
                    status: {
                        tone: status.tone,
                        label: nativeText(status.label, locale),
                    },
                }),
                ...(text !== undefined && { text }),
                ...(time !== undefined && {
                    time: {
                        value: time,
                        label: timeFormatter.format(new Date(time)),
                    },
                }),
                ...(measure && {
                    measure: new Intl.NumberFormat(
                        locale,
                        appUiMeasureFormats[measure.unit],
                    ).format(measure.value),
                }),
            }
        },
    }
}
