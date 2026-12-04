import { ToastProvider } from '@rentnerkev/toasts'
import { createRoot } from 'react-dom/client'

import { TOAST_PROVIDER_PROPS } from '@/config/toast.config.ts'
import en from '@/lib/Language/Locales/en.json'
import { AuthenticatedLanguageProvider } from '@/shared/Language/Hooks/useTranslationStore.ts'
import Preview from './Preview.tsx'
import { readPreview } from './config.ts'

const container = document.getElementById('preview')
if (container) {
    const root = createRoot(container)
    try {
        const config = await readPreview()
        root.render(
            <AuthenticatedLanguageProvider
                bootstrap={{
                    language: 'en',
                    resources: { en: { translation: en } },
                }}
            >
                <ToastProvider {...TOAST_PROVIDER_PROPS} locale="en">
                    <Preview config={config} />
                </ToastProvider>
            </AuthenticatedLanguageProvider>,
        )
    } catch (error) {
        root.render(
            <output role="alert">
                {error instanceof Error
                    ? error.message
                    : 'Could not load preview configuration'}
            </output>,
        )
    }
}
