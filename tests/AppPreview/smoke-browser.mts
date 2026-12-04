// Copied beside the pinned Platform browser fixture by preview:build --browser.
import { chromium, expect } from '@playwright/test'
import { mkdir } from 'node:fs/promises'
import { join } from 'node:path'

const [sdkRoot, shell, executablePath] = process.argv.slice(2)
if (!sdkRoot || !shell || !executablePath)
    throw new Error(
        'Expected SDK root, shell directory and Chromium executable',
    )

const fixture = join(import.meta.dir, 'sdk-preview-case')
const ui = join(fixture, 'ui')
const manifestPath = join(fixture, 'app.config.json')
const apiPath = join(fixture, 'api/openapi.json')
const capability = { id: 'proxy.hosts.read.v1', scope: 'proxyHosts' }
const manifest = {
    formatVersion: 1,
    id: 'rentnerproxy.preview-fixture',
    version: '1.0.0',
    display: {
        name: 'Preview fixture',
        summary: 'A mock app for the SDK preview.',
        license: 'MIT',
    },
    requires: {
        runtimeProfile: 'rentnerproxy-linux-v1',
        appProtocol: '>=1.0.0 <2.0.0',
        platformApi: '>=1.1.0 <2.0.0',
        uiBridge: '>=1.3.0 <2.0.0',
        engineCapabilities: [],
    },
    entrypoint: 'bin/app',
    api: 'api/openapi.json',
    ui: { entrypoint: 'ui/index.html', slots: ['navigation'] },
    providers: [],
    capabilities: [capability],
    permissions: ['view'],
    resources: {
        startupTimeoutMs: 10000,
        drainTimeoutMs: 2000,
        memoryMiB: 128,
        processLimit: 16,
    },
}
const baseApi = {
    openapi: '3.1.0',
    info: { title: 'Preview fixture', version: '1.0.0' },
    'x-rentnerproxy-ui': { routes: ['overview', 'dialog'] },
    paths: {},
}
const extensionApi = {
    ...baseApi,
    'x-rentnerproxy-extensions': {
        version: '1.0.0',
        extensions: [
            {
                target: 'app.page',
                id: 'overview',
                title: 'Overview',
                entry: 'overview',
                navigation: { group: 'apps', icon: 'puzzle' },
            },
            {
                target: 'proxyHosts.table.column',
                id: 'status',
                title: 'App status',
                entry: 'get-cells',
                action: 'open',
            },
            {
                target: 'proxyHosts.table.rowAction',
                id: 'open',
                title: 'Inspect host',
                entry: 'dialog',
            },
        ],
    },
    paths: {
        '/app/v1/api/get-cells': {
            post: {
                operationId: 'get-cells',
                'x-rentnerproxy-access': {
                    permissionKey: 'view',
                    results: {
                        capability,
                        listField: 'cells',
                        resourceIdField: 'proxyHostId',
                    },
                },
                responses: {
                    '200': {
                        content: {
                            'application/json': {
                                schema: {
                                    type: 'object',
                                    additionalProperties: false,
                                    properties: {
                                        cells: {
                                            type: 'array',
                                            items: {
                                                type: 'object',
                                                properties: {
                                                    proxyHostId: {
                                                        type: 'string',
                                                    },
                                                },
                                                required: ['proxyHostId'],
                                            },
                                        },
                                    },
                                },
                            },
                        },
                    },
                },
            },
        },
    },
}

await Promise.all([
    mkdir(ui, { recursive: true }),
    mkdir(join(fixture, 'api'), { recursive: true }),
])
const built = await Bun.build({
    entrypoints: [join(import.meta.dir, 'app/app.mts')],
    format: 'iife',
    target: 'browser',
    define: { 'process.env.NODE_ENV': '"production"' },
})
const [app] = built.outputs
if (!built.success || !app) throw new AggregateError(built.logs)
await Promise.all([
    Bun.write(manifestPath, JSON.stringify(manifest)),
    Bun.write(
        join(ui, 'index.html'),
        Bun.file(join(import.meta.dir, 'app/index.html')),
    ),
    Bun.write(join(ui, 'app.js'), app),
])

const browser = await chromium.launch({ executablePath, timeout: 15_000 })
try {
    // Both cases share the fixture assets but serve different OpenAPI documents.
    await smokeCase(baseApi, false)
    await smokeCase(extensionApi, true)
} finally {
    await browser.close()
}

async function smokeCase(api: typeof baseApi, extensions: boolean) {
    await Bun.write(apiPath, JSON.stringify(api))
    const preview = Bun.spawn(
        [
            process.execPath,
            '--no-env-file',
            join(sdkRoot!, 'scripts/app-preview.ts'),
            '--manifest',
            manifestPath,
            '--ui',
            ui,
            '--shell',
            shell!,
        ],
        {
            cwd: sdkRoot,
            stderr: 'inherit',
            stdout: 'pipe',
            windowsHide: true,
        },
    )
    const reader = preview.stdout.getReader()
    try {
        const signal = AbortSignal.timeout(10_000)
        const { value } = await Promise.race([
            reader.read(),
            new Promise<never>((_, reject) =>
                signal.addEventListener('abort', () => reject(signal.reason), {
                    once: true,
                }),
            ),
        ])
        const url = new TextDecoder()
            .decode(value)
            .match(/http:\/\/127\.0\.0\.1:\d+\//u)?.[0]
        if (!url)
            throw new Error('The preview did not provide its loopback URL')
        const origin = new URL(url).origin
        const context = await browser.newContext({ serviceWorkers: 'block' })
        try {
            const external: string[] = []
            await context.route('**/*', (route) => {
                if (new URL(route.request().url()).origin === origin)
                    return route.continue()
                external.push(route.request().url())
                return route.abort()
            })
            const page = await context.newPage()
            page.setDefaultTimeout(5000)
            const errors: string[] = []
            page.on('pageerror', (error) => errors.push(error.message))
            await page.goto(url)
            const button = page.getByRole('navigation').getByRole('button', {
                name: extensions ? 'Overview' : 'Preview fixture',
            })
            await expect(button).toHaveAttribute('aria-current', 'page')
            await expect(
                page.getByRole('heading', { name: 'Remote fixture' }),
            ).toBeVisible()
            await expect(page.locator('iframe')).toBeHidden()
            if (extensions) {
                const table = page.getByRole('table', {
                    name: 'Mock proxy hosts',
                })
                await expect(
                    table.getByRole('columnheader', { name: 'App status' }),
                ).toBeVisible()
                const row = table
                    .getByRole('row')
                    .filter({ hasText: 'web.example.test' })
                await expect(row.getByText('Mock data')).toBeVisible()
                await row
                    .getByRole('button', { name: 'Inspect host', exact: true })
                    .click()
                await expect(
                    page
                        .getByRole('dialog')
                        .getByRole('heading', { name: 'Fixture dialog' }),
                ).toBeVisible()
                await page.keyboard.press('Escape')
                await expect(page.getByRole('dialog')).toBeHidden()
            }
            expect(errors).toEqual([])
            expect(external).toEqual([])
            console.log(
                extensions
                    ? 'Preview browser: app page, host column and row dialog passed.'
                    : 'Preview browser: legacy navigation slot passed without extensions.',
            )
        } finally {
            await context.close()
        }
    } finally {
        preview.kill()
        await preview.exited
        reader.releaseLock()
    }
}
