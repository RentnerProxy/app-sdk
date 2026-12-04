import { expect, test } from 'bun:test'
import { link, mkdir, mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { startAppPreview } from '../../scripts/app-preview/server.ts'
import appConfig from '../../core/app-pipeline/tests/fixtures/app-manifest.json'

const first = '39def303-0df8-428d-b68e-28310601e96e'
const second = '9505b365-5484-4082-8aaf-9a4ffbefb826'
const capability = { id: 'proxy.hosts.read.v1', scope: 'proxyHosts' }
const declarations = {
    'x-rentnerproxy-ui': { routes: ['overview', 'host'] },
    'x-rentnerproxy-extensions': {
        version: '1.0.0',
        extensions: [
            {
                target: 'app.page',
                id: 'checks',
                title: 'Checks',
                entry: 'overview',
                navigation: { group: 'apps', icon: 'puzzle' },
            },
            {
                target: 'proxyHosts.table.column',
                id: 'status',
                title: 'Status',
                entry: 'get-cells',
                action: 'open',
            },
            {
                target: 'proxyHosts.table.rowAction',
                id: 'open',
                title: 'Open details',
                entry: 'host',
            },
        ],
    },
}
const api = {
    ...declarations,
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
                    200: {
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
                                                required: ['proxyHostId'],
                                                properties: {
                                                    proxyHostId: {
                                                        type: 'string',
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
        },
    },
}

test('serves a detached shell, a packaged frame and host-specific mock cells', async () => {
    const root = await mkdtemp(join(tmpdir(), 'app-sdk-preview-test-'))
    const uiDirectory = join(root, 'ui')
    const shellDirectory = join(root, 'shell')
    const manifest = join(root, 'app.config.json')
    const mocks = join(root, 'mocks.json')
    try {
        await Promise.all(
            ['api', 'ui/nested', 'shell'].map((dir) =>
                mkdir(join(root, dir), { recursive: true }),
            ),
        )
        await Promise.all([
            Bun.write(
                manifest,
                JSON.stringify({
                    ...appConfig,
                    ui: { ...appConfig.ui, entrypoint: 'ui/nested/index.html' },
                    requires: {
                        ...appConfig.requires,
                        platformApi: '>=1.1.0 <2.0.0',
                        uiBridge: '>=1.3.0 <2.0.0',
                    },
                    capabilities: [capability],
                    permissions: ['view'],
                }),
            ),
            Bun.write(join(root, 'api/openapi.json'), JSON.stringify(api)),
            Bun.write(
                mocks,
                JSON.stringify({
                    operations: {
                        'get-cells': {
                            cells: [
                                { proxyHostId: first, text: 'Ready' },
                                { proxyHostId: second, text: 'Pending' },
                            ],
                        },
                    },
                }),
            ),
            Bun.write(
                join(uiDirectory, 'nested/index.html'),
                '<!doctype html><title>App frame</title>',
            ),
            Bun.write(join(uiDirectory, 'nested/app.js'), 'export {}'),
            Bun.write(
                join(shellDirectory, 'index.html'),
                '<!doctype html><title>Preview shell</title>',
            ),
            Bun.write(join(shellDirectory, 'preview.js'), 'export {}'),
            Bun.write(join(shellDirectory, 'preview.css'), 'body {}'),
        ])
        // The npm installer may link the packaged shell to its cache.
        await link(
            join(shellDirectory, 'index.html'),
            join(root, 'cached-preview.html'),
        )
        const server = await startAppPreview({
            manifest,
            uiDirectory,
            shellDirectory,
            mocks,
        })
        try {
            expect(server.url.hostname).toBe('127.0.0.1')
            const get = (path: string, init?: RequestInit) =>
                fetch(new URL(path, server.url), init)
            expect(await (await get('/')).text()).toContain('Preview shell')
            expect(
                (await get('/preview.css')).headers.get('content-type'),
            ).toContain('text/css')
            const configuration: unknown = await (
                await get('/preview.json')
            ).json()
            expect(configuration).toMatchObject({
                manifest: { ui: { entrypoint: 'ui/nested/index.html' } },
                openapi: declarations,
                hosts: [
                    { id: first, domains: ['web.example.test'] },
                    { id: second, domains: ['api.example.test'] },
                ],
                uiBridgeVersion: '1.3.0',
            })
            if (
                typeof configuration !== 'object' ||
                configuration === null ||
                !('frameBase' in configuration) ||
                typeof configuration.frameBase !== 'string'
            )
                throw new Error('Expected the app frame base')
            const frameBase = configuration.frameBase
            expect(frameBase).toMatch(/^\/__app-ui\/[^/]+\/$/u)
            const frame = await get(`${frameBase}nested/index.html`, {
                headers: {
                    'Sec-Fetch-Dest': 'iframe',
                    'Sec-Fetch-Mode': 'navigate',
                    'Sec-Fetch-Site': 'same-origin',
                },
            })
            expect(await frame.text()).toContain('App frame')
            expect(frame.headers.get('content-security-policy')).toContain(
                'sandbox allow-scripts',
            )
            const js = await get(`${frameBase}nested/app.js`, {
                headers: {
                    'Sec-Fetch-Dest': 'script',
                    'Sec-Fetch-Mode': 'cors',
                    Origin: 'null',
                },
            })
            expect(await js.text()).toBe('export {}')
            expect(js.headers.get('access-control-allow-origin')).toBe('null')

            const request = {
                method: 'POST',
                headers: {
                    'Content-Type': 'application/json',
                    Origin: server.url.origin,
                },
                body: JSON.stringify({
                    requestId: 'call',
                    idempotencyKey: 'call',
                    operationId: 'get-cells',
                    payload: { proxyHostIds: [first] },
                }),
            }
            expect(await (await get('/call', request)).json()).toEqual({
                ok: true,
                payload: { cells: [{ proxyHostId: first, text: 'Ready' }] },
            })
            expect(
                (
                    await get('/call', {
                        ...request,
                        headers: { Origin: 'null' },
                    })
                ).status,
            ).toBe(403)
            expect(
                (
                    await get('/preview.json', {
                        headers: { Host: 'elsewhere.example.test' },
                    })
                ).status,
            ).toBe(403)
        } finally {
            await server.stop(true)
        }
    } finally {
        await rm(root, { recursive: true, force: true })
    }
})
