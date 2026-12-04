import {
    hostTableCellsRequest,
    hostTableCellsResult,
    operationAccess,
} from '@rentnerproxy/app-contracts/schemas'
import { realpath } from 'node:fs/promises'
import {
    appAssetResponse,
    previewAsset,
    privateHeaders,
    shellFiles,
} from './assets.ts'
import { isRecord, readPreviewConfig, type JsonRecord } from './config.ts'

type PreviewConfig = Awaited<ReturnType<typeof readPreviewConfig>>
type ResultsPolicy = NonNullable<
    ReturnType<typeof operationAccess.parse>['results']
>

interface PreviewOptions {
    readonly manifest: string
    readonly uiDirectory: string
    readonly shellDirectory: string
    readonly mocks?: string
}

function problem(
    requestId: string,
    status: number,
    code: string,
    title: string,
) {
    return Response.json(
        {
            ok: false,
            problem: {
                requestId,
                status,
                code,
                title,
                type: `urn:rentnerproxy:problem:${code}`,
            },
        },
        { headers: privateHeaders },
    )
}

function isId(value: unknown): value is string {
    return (
        typeof value === 'string' && /^[a-z0-9][a-z0-9_-]{0,63}$/u.test(value)
    )
}

function filterMockResults(
    payload: JsonRecord,
    { listField, resourceIdField }: ResultsPolicy,
    hosts: ReadonlySet<string>,
) {
    const items = Object.hasOwn(payload, listField)
        ? payload[listField]
        : undefined
    if (
        !Array.isArray(items) ||
        Object.keys(payload).some(
            (key) => key !== listField && key !== 'nextCursor',
        )
    )
        return undefined
    const hasCursor = Object.hasOwn(payload, 'nextCursor')
    const cursor = payload.nextCursor
    if (
        hasCursor &&
        cursor !== null &&
        (typeof cursor !== 'string' || !/^[A-Za-z0-9_-]{1,256}$/u.test(cursor))
    )
        return undefined

    const visible = items.filter((item: unknown) => {
        if (!isRecord(item) || !Object.hasOwn(item, resourceIdField))
            return false
        const resource = item[resourceIdField]
        return isId(resource) && hosts.has(resource)
    })
    return {
        [listField]: visible,
        ...(hasCursor && { nextCursor: cursor }),
    }
}

async function mockCall(request: Request, config: PreviewConfig) {
    if (request.headers.get('content-type') !== 'application/json')
        return new Response(null, { status: 415 })
    const body: unknown = await request.json().catch(() => undefined)
    if (
        !isRecord(body) ||
        !isId(body.requestId) ||
        !isId(body.operationId) ||
        !isId(body.idempotencyKey) ||
        !isRecord(body.payload)
    )
        return problem(
            'preview',
            400,
            'invalidRequest',
            'An app API request is required',
        )

    const path = config.paths[`/app/v1/api/${body.operationId}`]
    const post = isRecord(path) ? path.post : undefined
    if (!isRecord(post) || post.operationId !== body.operationId)
        return problem(
            body.requestId,
            404,
            'notFound',
            'The operation is not declared',
        )
    const access = operationAccess.safeParse(post['x-rentnerproxy-access'])
    if (
        !access.success ||
        !config.manifest.permissions.includes(access.data.permissionKey)
    )
        return problem(
            body.requestId,
            403,
            'scopeDenied',
            'The operation permission is not declared',
        )

    const { resource, results } = access.data
    const policies = [resource, results].filter(
        (policy) => policy !== undefined,
    )
    for (const { capability } of policies) {
        if (
            !config.manifest.capabilities.some(
                ({ id, scope }) =>
                    id === capability.id && scope === capability.scope,
            )
        )
            return problem(
                body.requestId,
                403,
                'scopeDenied',
                'The operation capability is not declared',
            )
        if (capability.scope !== 'proxyHosts')
            return problem(
                body.requestId,
                403,
                'scopeDenied',
                'The preview only supports proxyHosts resource and results policies',
            )
    }

    const hosts = new Set(config.hosts.map(({ id }) => id))
    if (resource) {
        const field = resource.resourceIdField
        const id = Object.hasOwn(body.payload, field)
            ? body.payload[field]
            : undefined
        if (!isId(id))
            return problem(
                body.requestId,
                400,
                'invalidRequest',
                'Expected a mock proxy host ID',
            )
        if (!hosts.has(id))
            return problem(
                body.requestId,
                403,
                'scopeDenied',
                'The host is not in the preview roster',
            )
    }

    const column = config.columnOperations.has(body.operationId)
    let visible: ReadonlySet<string> = hosts
    let payload = config.responses.get(body.operationId)
    if (column) {
        const requestHosts = hostTableCellsRequest.safeParse(body.payload)
        if (!requestHosts.success)
            return problem(
                body.requestId,
                400,
                'invalidRequest',
                'Expected mock host IDs',
            )
        visible = new Set(
            requestHosts.data.proxyHostIds.filter((id) => hosts.has(id)),
        )
        payload ??= {
            cells: [...visible].map((proxyHostId) => ({
                proxyHostId,
                text: 'Mock data',
            })),
        }
    }
    if (payload === undefined)
        return problem(
            body.requestId,
            404,
            'notFound',
            'No mock response is configured for this operation',
        )
    if (results) {
        payload = filterMockResults(payload, results, visible)
        if (!payload)
            return problem(
                body.requestId,
                502,
                'invalidResponse',
                'The mock response must contain the declared results list and optional nextCursor',
            )
    }
    if (column && !hostTableCellsResult.safeParse(payload).success)
        return problem(
            body.requestId,
            502,
            'invalidResponse',
            'The mock response does not contain valid host cells',
        )
    return Response.json({ ok: true, payload }, { headers: privateHeaders })
}

export async function startAppPreview(options: PreviewOptions) {
    const [config, directory, shell] = await Promise.all([
        readPreviewConfig(options.manifest, options.mocks),
        realpath(options.uiDirectory),
        realpath(options.shellDirectory).catch(() => {
            throw new Error(
                'Platform preview bundle is missing. Supply --shell with a built Platform preview.',
            )
        }),
    ])
    const frameBase = `/__app-ui/${crypto.randomUUID()}/`
    const assets = await Promise.all(
        // Package managers may hard-link the installed bundle to their local cache.
        shellFiles.map((name) => previewAsset(shell, name, true)),
    )
    const [html, script, style] = assets
    if (!html || !script || !style)
        throw new Error(
            'Expected index.html, preview.js and preview.css in the Platform preview bundle',
        )
    if (!(await previewAsset(directory, config.entrypoint)))
        throw new Error(
            `UI entrypoint is missing from the built UI directory: ${config.entrypoint}`,
        )
    const { manifest, openapi, uiBridgeVersion, hosts, entrypoint } = config

    return Bun.serve({
        hostname: '127.0.0.1',
        port: 0,
        maxRequestBodySize: 64 * 1024,
        fetch(request, server) {
            const {
                pathname,
                search,
                origin: requestUrlOrigin,
            } = new URL(request.url)
            const origin = server.url.origin
            const requestOrigin = request.headers.get('origin')
            if (
                request.headers.get('host') !== server.url.host ||
                requestUrlOrigin !== origin
            )
                return new Response(null, { status: 403 })
            if (search) return new Response(null, { status: 404 })
            if (pathname.startsWith(frameBase) && request.method === 'GET')
                return appAssetResponse(
                    request,
                    directory,
                    pathname.slice(frameBase.length),
                    entrypoint,
                    origin,
                    frameBase,
                )
            if (requestOrigin !== null && requestOrigin !== origin)
                return new Response(null, { status: 403 })
            if (pathname === '/call' && request.method === 'POST')
                return requestOrigin === origin
                    ? mockCall(request, config)
                    : new Response(null, { status: 403 })
            if (request.method !== 'GET')
                return new Response(null, { status: 405 })

            const assetHeaders = {
                ...privateHeaders,
                'Cross-Origin-Resource-Policy': 'same-origin',
            }
            switch (pathname) {
                case '/':
                    return new Response(html, {
                        headers: {
                            ...assetHeaders,
                            'Content-Type': 'text/html; charset=utf-8',
                            'Content-Security-Policy': [
                                "default-src 'none'",
                                "base-uri 'none'",
                                "frame-ancestors 'none'",
                                `frame-src ${origin}${frameBase}`,
                                "script-src 'self'",
                                "style-src 'self' 'unsafe-inline'",
                                "font-src 'self' data:",
                                "img-src 'self' data:",
                                "connect-src 'self'",
                            ].join('; '),
                        },
                    })
                case '/preview.js':
                    return new Response(script, {
                        headers: {
                            ...assetHeaders,
                            'Content-Type': 'text/javascript; charset=utf-8',
                        },
                    })
                case '/preview.css':
                    return new Response(style, {
                        headers: {
                            ...assetHeaders,
                            'Content-Type': 'text/css; charset=utf-8',
                        },
                    })
                case '/preview.json':
                    return Response.json(
                        {
                            manifest,
                            openapi,
                            uiBridgeVersion,
                            hosts,
                            frameBase,
                        },
                        { headers: assetHeaders },
                    )
                default:
                    return new Response(null, { status: 404 })
            }
        },
    })
}
