#!/usr/bin/env bun
import { resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { startAppPreview } from './app-preview/server.ts'

const usage = `Usage: rentnerproxy-app-preview --ui <built-ui-directory> [options]

  --manifest <file>   App manifest or source config (default: app.json or app.config.json)
  --mocks <file>      JSON with hosts [{id, domains}] and operation response objects
                     in operations {operationId: response}
  --shell <dir>       Directory with index.html, preview.js and preview.css
  --help              Show this help`

async function main() {
    const { values } = parseArgs({
        options: {
            ui: { type: 'string' },
            manifest: { type: 'string' },
            mocks: { type: 'string' },
            shell: { type: 'string' },
            help: { type: 'boolean' },
        },
    })
    if (values.help) {
        console.log(usage)
        return
    }
    if (!values.ui) throw new Error(usage)
    const manifest =
        values.manifest ??
        ((await Bun.file('app.json').exists()) ? 'app.json' : 'app.config.json')
    const server = await startAppPreview({
        manifest,
        uiDirectory: values.ui,
        mocks: values.mocks,
        shellDirectory: values.shell ?? resolve(import.meta.dir, '../preview'),
    })
    console.log(`App preview listening on ${server.url.href}`)
}

if (import.meta.main) {
    try {
        await main()
    } catch (error) {
        console.error(error instanceof Error ? error.message : String(error))
        process.exitCode = 1
    }
}
