import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { resolve } from 'node:path'
import { defineConfig } from 'vite'

export default defineConfig({
    root: resolve('web/src/appSdkPreview'),
    publicDir: false,
    envDir: false,
    resolve: {
        alias: { '@': resolve('web/src') },
        dedupe: ['react', 'react-dom'],
    },
    plugins: [react(), tailwindcss()],
    build: {
        outDir: resolve('sdk-preview-output'),
        emptyOutDir: true,
        cssCodeSplit: false,
        assetsInlineLimit: () => true,
        modulePreload: false,
        license: { fileName: '.vite/licenses.json' },
        rolldownOptions: {
            output: {
                codeSplitting: false,
                entryFileNames: 'preview.js',
                assetFileNames: 'preview[extname]',
            },
        },
    },
})
