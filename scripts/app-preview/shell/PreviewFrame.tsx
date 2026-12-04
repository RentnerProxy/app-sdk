import AppFrameView from '@/features/AppUi/Components/AppFrameView.tsx'
import type { AppUiSlot } from '@/lib/AppUi/contract.ts'
import useTranslationStore from '@/shared/Language/Hooks/useTranslationStore.ts'
import { Modal } from '@/shared/Modal/index.tsx'
import { ModalActionButton } from '@/shared/Modal/Components/ModalActions.tsx'
import type { PreviewConfig } from './config.ts'
import usePreviewFrame from './Hooks/usePreviewFrame.ts'

interface PreviewFrameProps {
    readonly config: PreviewConfig
    readonly slot: AppUiSlot
    readonly route: string
    readonly hostActionId?: string
    readonly hostId?: string
}

export default function PreviewFrame({
    config,
    ...initial
}: PreviewFrameProps) {
    const { t } = useTranslationStore()
    const { state, handler } = usePreviewFrame(config, initial)
    return (
        <>
            {state.disconnected ? (
                <output>{t('appUi.unavailable')}</output>
            ) : (
                <AppFrameView {...state.frame} />
            )}
            <Modal
                open={state.confirmation !== undefined}
                onOpenChange={(open) => {
                    if (!open) handler.settle('cancelled')
                }}
                title={t('appUi.confirmTitle')}
                description={
                    state.confirmation
                        ? t('appUi.confirmDescription', {
                              name: config.app.name,
                              dialog: state.confirmation.dialogId,
                          })
                        : ''
                }
                size="sm"
                footer={
                    <>
                        <ModalActionButton
                            variant="secondary"
                            onClick={() => handler.settle('cancelled')}
                        >
                            {t('common.cancel')}
                        </ModalActionButton>
                        <ModalActionButton
                            variant="primary"
                            onClick={() => handler.settle('confirmed')}
                        >
                            {t('common.confirm')}
                        </ModalActionButton>
                    </>
                }
            />
        </>
    )
}
