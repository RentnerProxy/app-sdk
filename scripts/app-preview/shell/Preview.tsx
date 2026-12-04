import AppExtensionIcon from '@/features/AppUi/Components/AppExtensionIcon.tsx'
import AppDialogSurfaceModal from '@/features/AppUi/Components/AppDialogSurfaceModal.tsx'
import AppHostTableCell from '@/features/AppUi/Components/AppHostTableCell.tsx'
import AppPage from '@/features/AppUi/Components/AppPage.tsx'
import { nativeText } from '@/lib/AppUi/native-presentation.ts'
import type { AppUiHostAction } from '@/lib/AppUi/contract.ts'
import { buttonClassName } from '@/shared/Buttons/buttonStyles.ts'
import useTranslationStore from '@/shared/Language/Hooks/useTranslationStore.ts'
import type { PreviewConfig, PreviewHost } from './config.ts'
import useMockHostTable from './Hooks/useMockHostTable.ts'
import usePreviewLogic from './Hooks/usePreviewLogic.ts'
import PreviewFrame from './PreviewFrame.tsx'

export default function Preview({
    config,
}: {
    readonly config: PreviewConfig
}) {
    const { app } = config
    const { locale } = useTranslationStore()
    const { state, handler } = usePreviewLogic(config)
    return (
        <main className="mx-auto grid max-w-7xl gap-8 p-6 text-ink">
            {app.pages.length ? (
                <nav
                    aria-label="App navigation"
                    className="flex flex-wrap gap-2"
                >
                    {app.pages.map((page) => (
                        <button
                            key={page.id}
                            type="button"
                            aria-current={
                                page.id === state.page?.id ? 'page' : undefined
                            }
                            className={buttonClassName(
                                page.id === state.page?.id
                                    ? 'primary'
                                    : 'secondary',
                            )}
                            onClick={() => handler.selectPage(page)}
                        >
                            <AppExtensionIcon
                                icon={page.icon}
                                className="size-4"
                            />
                            {nativeText(page.title, locale)}
                        </button>
                    ))}
                </nav>
            ) : null}
            {state.page ? (
                <AppPage
                    key={state.page.id}
                    title={nativeText(state.page.title, locale)}
                >
                    <PreviewFrame
                        config={config}
                        slot="navigation"
                        route={state.page.route}
                    />
                </AppPage>
            ) : null}
            <PreviewHosts config={config} onAction={handler.openAction} />
            <AppDialogSurfaceModal
                open={state.action !== undefined}
                onOpenChange={handler.changeDialog}
                title={
                    state.action
                        ? nativeText(state.action.action.title, locale)
                        : ''
                }
                description={state.action?.host.domains.join(', ') ?? ''}
            >
                {state.action ? (
                    <PreviewFrame
                        key={state.action.key}
                        config={config}
                        slot="proxyHostTab"
                        route={state.action.action.route}
                        hostActionId={state.action.action.id}
                        hostId={state.action.host.id}
                    />
                ) : null}
            </AppDialogSurfaceModal>
        </main>
    )
}

function PreviewHosts({
    config,
    onAction,
}: {
    readonly config: PreviewConfig
    readonly onAction: (action: AppUiHostAction, host: PreviewHost) => void
}) {
    const { app, hosts } = config
    const { locale } = useTranslationStore()
    const table = useMockHostTable(config)
    const hasActions = app.hostActions.length > 0
    if (!app.hostColumns.length && !hasActions) return null
    return (
        <div className="overflow-x-auto rounded-xl border border-border bg-surface">
            <table className="w-full text-left text-sm">
                <caption className="p-4 text-left font-semibold">
                    Mock proxy hosts
                </caption>
                <thead className="bg-surface-raised">
                    <tr>
                        <th scope="col" className="px-4 py-3">
                            Host
                        </th>
                        {app.hostColumns.map(({ id, title }) => (
                            <th scope="col" key={id} className="px-4 py-3">
                                {nativeText(title, locale)}
                            </th>
                        ))}
                        {hasActions ? (
                            <th scope="col" className="px-4 py-3">
                                Actions
                            </th>
                        ) : null}
                    </tr>
                </thead>
                <tbody>
                    {hosts.map((host) => (
                        <tr key={host.id} className="border-t border-border">
                            <th scope="row" className="px-4 py-3 font-medium">
                                {host.domains.join(', ')}
                            </th>
                            {app.hostColumns.map((column) => {
                                const action = app.hostActions.find(
                                    ({ id }) => id === column.action,
                                )
                                return (
                                    <td key={column.id} className="px-4 py-3">
                                        <AppHostTableCell
                                            view={table.cell(
                                                column.id,
                                                host.id,
                                            )}
                                            hostName={host.domains.join(', ')}
                                            onOpen={
                                                action
                                                    ? () =>
                                                          onAction(action, host)
                                                    : undefined
                                            }
                                        />
                                    </td>
                                )
                            })}
                            {hasActions ? (
                                <td className="px-4 py-3">
                                    <div className="flex flex-wrap gap-2">
                                        {app.hostActions.map((action) => (
                                            <button
                                                key={action.id}
                                                type="button"
                                                className={buttonClassName(
                                                    'secondary',
                                                )}
                                                onClick={() =>
                                                    onAction(action, host)
                                                }
                                            >
                                                {nativeText(
                                                    action.title,
                                                    locale,
                                                )}
                                            </button>
                                        ))}
                                    </div>
                                </td>
                            ) : null}
                        </tr>
                    ))}
                </tbody>
            </table>
        </div>
    )
}
