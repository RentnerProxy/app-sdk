import { describe, expect, test } from 'bun:test'
import { createHash } from 'node:crypto'
import httpFixtures from '../../contracts/v1/http-fixtures.json'
import fixtures from '../../contracts/v1/protocol-fixtures.json'
import probeFixtures from '../../contracts/v1/upstream-probe-fixtures.json'
import {
    pathParameterSchemas,
    type HttpOperationDefinition,
} from '../../contracts/v1/http-operations.ts'
import { providerProfile } from '../../contracts/v1/manifest.ts'
import { buildContractDocuments } from '../../contracts/v1/schemas.ts'
import {
    ContractError,
    httpOperations,
    parseHttpEvent,
    parseHttpResponse,
    parseProtocolDocument,
    prepareHttpRequest,
    rpcLimits,
    type HttpOperationName,
    type ProtocolDocument,
    type ProtocolDocumentName,
} from '../../contracts/v1/index.ts'

function sha(text: string) {
    return createHash('sha256').update(text, 'utf8').digest('hex')
}

function dockerSnapshot(count: number): ProtocolDocument<'DockerInventory'> {
    return {
        connectionId: 'platform-docker',
        configurationRevision: 42,
        configured: true,
        enabled: true,
        status: 'ready',
        stale: false,
        error: null,
        candidates: Array.from({ length: count }, (_, index) => ({
            containerId: index.toString(16).padStart(64, '0'),
            sourceId: 'compose:' + 'p'.repeat(128) + '/' + 's'.repeat(128),
            domains: ['shared.example'],
            target: {
                scheme: 'https',
                address: '2001:db8::1',
                port: 443,
                network: 'frontend',
            },
            issues: ['source_conflict', 'domain_conflict'],
        })),
    }
}

describe('app protocol v1', () => {
    for (const fixture of fixtures.cases) {
        test(fixture.schema + ' ' + fixture.title, () => {
            const name = fixture.schema as ProtocolDocumentName
            if (fixture.valid) {
                const parsed: unknown = parseProtocolDocument(
                    name,
                    fixture.document,
                )
                expect(parsed).toEqual(fixture.document)
            } else {
                expect(() =>
                    parseProtocolDocument(name, fixture.document),
                ).toThrow(ContractError)
            }
        })
    }

    test('reads one bounded Docker snapshot, including overlapping sources', () => {
        const result = parseHttpResponse(
            'getDockerInventory',
            200,
            dockerSnapshot(256),
        )
        expect(result.ok && result.data.candidates.length).toBe(256)
        expect(() =>
            parseHttpResponse('getDockerInventory', 200, dockerSnapshot(257)),
        ).toThrow(ContractError)
    })

    test('bounds monitoring samples at one per host of 1,000 hosts', () => {
        const result = (count: number) => ({
            profile: 'monitoring' as const,
            payload: {
                samples: Array.from({ length: count }, (_, index) => ({
                    serviceId: 'host-' + index,
                    observedAt: '2026-11-17T10:00:00.000Z',
                    healthy: true as const,
                    proxyHostId: 'host-' + index,
                    state: 'healthy' as const,
                    latencyMs: index,
                })),
            },
        })
        expect(parseProtocolDocument('ProviderResult', result(1_000))).toEqual(
            result(1_000),
        )
        expect(() =>
            parseProtocolDocument('ProviderResult', result(1_001)),
        ).toThrow(ContractError)
    })

    test('rejects unknown schema names', () => {
        expect(() =>
            parseProtocolDocument('constructor' as ProtocolDocumentName, {}),
        ).toThrow(ContractError)
    })

    test('returns the type of the selected protocol document', () => {
        const readiness = parseProtocolDocument('AppReadiness', {
            ready: true,
            protocolVersion: '1.0.0',
            providers: [],
        })
        expect(readiness.ready).toBe(true)
        expect(readiness.providers).toEqual([])
    })

    test('bounds the depth of decoded wire JSON', () => {
        let document: Record<string, unknown> = {}
        for (let depth = 1; depth < rpcLimits.maxJsonDepth; depth++) {
            document = { nested: document }
        }
        expect(parseProtocolDocument('AppApiPayload', document)).toBeDefined()
        expect(() =>
            parseProtocolDocument('AppApiPayload', { nested: document }),
        ).toThrow(ContractError)
    })

    test('advertises the private direction, authentication, and request controls', () => {
        const { paths, components } = buildContractDocuments()['openapi.json']
        const app = paths['/app/v1/ready'].get
        const platform = paths['/platform/v1/context'].get
        if (!app || !platform)
            throw new Error('Required app operations are missing.')
        expect(app['x-rentnerproxy-socket']).toBe('app.sock')
        expect(app.security).toEqual([{ AppCredential: [] }])
        expect(platform['x-rentnerproxy-socket']).toBe('core.sock')
        expect(platform.security).toEqual([{ CoreCredential: [] }])
        for (const operation of [app, platform]) {
            expect(operation.parameters).toContainEqual({
                $ref: '#/components/parameters/Installation',
            })
            expect(operation.parameters).toContainEqual({
                $ref: '#/components/parameters/Generation',
            })
        }
        expect(
            paths['/platform/v1/operations/{operationId}/cancel'].post
                ?.parameters,
        ).toContainEqual({ $ref: '#/components/parameters/IdempotencyKey' })
        expect(paths['/platform/v1/events'].get?.parameters).toContainEqual({
            $ref: '#/components/parameters/ResumeCursor',
        })
        expect(components.parameters.ResumeCursor.name).toBe('Last-Event-ID')
    })

    test('advertises one OpenAPI route per SDK operation', () => {
        const { paths } = buildContractDocuments()['openapi.json']
        const operations = Object.entries(httpOperations)
        expect(
            Object.values(paths).flatMap((item) => Object.keys(item)),
        ).toHaveLength(operations.length)
        for (const [name, { method, path, socket, status }] of operations) {
            const metadata = paths[path]?.[method === 'GET' ? 'get' : 'post']
            expect(metadata?.operationId).toBe(name)
            expect(metadata?.['x-rentnerproxy-socket']).toBe(socket)
            expect(metadata?.responses[status]).toBeDefined()
        }
    })

    test('restricts each path parameter to its protocol document', () => {
        const { paths, components } = buildContractDocuments()['openapi.json']
        const operations: [string, HttpOperationDefinition][] =
            Object.entries(httpOperations)
        for (const [, { method, path, pathParameter }] of operations) {
            if (!pathParameter) continue
            const metadata = paths[path]?.[method === 'GET' ? 'get' : 'post']
            expect(metadata?.parameters).toContainEqual({
                $ref: '#/components/parameters/' + pathParameter,
            })
            expect(components.parameters[pathParameter]).toEqual({
                name: pathParameter,
                in: 'path',
                required: true,
                schema: {
                    $ref:
                        '#/components/schemas/' +
                        pathParameterSchemas[pathParameter],
                },
            })
        }
    })

    test('bounds the permission keys of the UI context like the manifest permissions', () => {
        const { $defs } = buildContractDocuments()['contracts.schema.json']
        const declared = $defs.AppManifest.properties?.permissions
        const context = $defs.UiBridgeMessage.oneOf?.find(
            ({ properties }) =>
                typeof properties?.type === 'object' &&
                properties.type.const === 'context',
        )
        if (typeof declared !== 'object' || !context)
            throw new Error('The permission schemas are missing.')
        expect(declared).toMatchObject({ type: 'array', maxItems: 64 })
        expect(context.properties?.permissionKeys).toMatchObject({
            type: 'array',
            maxItems: declared.maxItems,
            items: declared.items,
        })
        expect(context.required).not.toContain('permissionKeys')
    })

    test('accepts exactly the provider profiles as legacy handoff domains', () => {
        const { $defs } = buildContractDocuments()['contracts.schema.json']
        expect($defs.LegacyHandoffDomain.enum).toEqual(providerProfile.options)
        for (const domain of providerProfile.options) {
            const { path } = prepareHttpRequest('getLegacyHandoff', {
                pathParameter: domain,
            })
            expect(path).toBe('/platform/v1/legacy-handoffs/' + domain)
        }
        expect(() =>
            prepareHttpRequest('getLegacyHandoff', {
                pathParameter: 'proxy-hosts',
            }),
        ).toThrow(ContractError)
    })

    test('aborts a legacy handoff like it begins and commits one', () => {
        const { abortLegacyHandoff: abort, commitLegacyHandoff: commit } =
            httpOperations
        expect(abort).toMatchObject({
            socket: 'core.sock',
            method: 'POST',
            path: '/platform/v1/legacy-handoffs/{domain}/abort',
            pathParameter: 'domain',
            idempotencyKey: true,
            status: 200,
            request: 'LegacyHandoffAbort',
            response: 'LegacyHandoffAbortResult',
        })
        // Commit sets the conventions: the same socket and domain parameter, an idempotency
        // key, and 409 for a conflict with the recorded export.
        expect(abort.socket).toBe(commit.socket)
        expect(abort.pathParameter).toBe(commit.pathParameter)
        expect(Object.keys(abort.failures)).toEqual(
            Object.keys(commit.failures).filter((status) => status !== '404'),
        )
        const request = prepareHttpRequest('abortLegacyHandoff', {
            pathParameter: 'monitoring',
            idempotencyKey: 'abort-1',
            body: { digest: 'a'.repeat(64), reason: 'invalidExport' },
        })
        expect(request.path).toBe(
            '/platform/v1/legacy-handoffs/monitoring/abort',
        )
        expect(request.method).toBe('POST')
    })

    test('documents the problem codes of an abort', () => {
        const { paths } = buildContractDocuments()['openapi.json']
        const abort = paths['/platform/v1/legacy-handoffs/{domain}/abort'].post
        expect(abort?.description).toContain('handoffCommitted')
        expect(abort?.description).toContain('idempotencyConflict')
        expect(abort?.responses[409]).toBeDefined()
    })

    test('derives the documented handoff digest from the part hashes', () => {
        // The platform hashes the compact JSON of each part. The digest hashes the label, the
        // domain, the part count and those hashes, joined by single line feeds.
        const label = 'rentnerproxy-legacy-feature-handoff-v1'
        const parts = [{ hostId: 'a' }, 'ä', [1, null]]
        const hashes = parts.map((part) => sha(JSON.stringify(part)))
        expect(
            sha(
                [label, 'monitoring', String(parts.length), ...hashes].join(
                    '\n',
                ),
            ),
        ).toBe(
            'bf4399097a734a8081fccefcb0b49112274ba735712551c9bcb4617aaa83f7b4',
        )
        expect(sha([label, 'monitoring', '0'].join('\n'))).toBe(
            '082679b80cdf6153a56cf58b1ed111fe89ecb97e65a3b40e9533da0386642755',
        )
        const { $defs } = buildContractDocuments()['contracts.schema.json']
        expect(JSON.stringify($defs)).toContain(label)
    })

    const decimals = (length: number) => Array.from({ length }, () => 0.000_001)
    const partSizes: [string, () => unknown, boolean][] = [
        ['ASCII at the limit', () => 'a'.repeat(262_142), true],
        ['ASCII above the limit', () => 'a'.repeat(262_143), false],
        ['UTF-8 at the limit', () => 'ä'.repeat(131_071), true],
        ['escapes at the limit', () => '\n'.repeat(131_071), true],
        ['escapes above the limit', () => '\n'.repeat(131_072), false],
        ['decimals at the limit', () => decimals(29_127), true],
        ['decimals above the limit', () => decimals(29_128), false],
    ]
    for (const [label, part, valid] of partSizes) {
        test('bounds a legacy handoff part: ' + label, () => {
            const check = () =>
                parseProtocolDocument('LegacyHandoffPart', {
                    sequence: 0,
                    part: part(),
                })
            if (valid) expect(check()).toBeDefined()
            else expect(check).toThrow(ContractError)
        })
    }
})

type ProbeOutcome = ProtocolDocument<'UpstreamProbeOutcome'>
type MonitoringOutcome = {
    status: string
    code: string
    durationMs: number | null
    httpStatus: number | null
} | null

const unknownOutcome = (code: string): MonitoringOutcome => ({
    status: 'unknown',
    code,
    durationMs: null,
    httpStatus: null,
})
const unreachableCodes = new Set([
    'upstream_unreachable',
    'upstream_timeout',
    'upstream_dns_failed',
])

/** Classifies a probe result as the contract describes built-in host monitoring. */
function monitoringOutcome(
    result: ProbeOutcome,
    expectedStatus: number,
): MonitoringOutcome {
    if (result.outcome === 'busy') return unknownOutcome('busy')
    if (result.outcome === 'unavailable')
        return unknownOutcome('runtime_unavailable')
    if (result.outcome !== 'probed') return null
    const { failure, httpStatus, durationMs } = result
    if (failure?.stage === 'configuration') return unknownOutcome(failure.code)
    if (failure?.stage === 'tls')
        return {
            status: 'unhealthy',
            code: 'tls_failed',
            durationMs,
            httpStatus: null,
        }
    if (failure === null && httpStatus !== null) {
        const accepted =
            httpStatus === expectedStatus ||
            (expectedStatus === 200 && httpStatus >= 200 && httpStatus < 400)
        return {
            status: accepted ? 'healthy' : 'unhealthy',
            code: accepted ? 'expected_status' : 'unexpected_status',
            durationMs,
            httpStatus,
        }
    }
    if (failure?.stage === 'upstream' && unreachableCodes.has(failure.code))
        return {
            status: 'unhealthy',
            code: failure.code,
            durationMs,
            httpStatus: null,
        }
    return unknownOutcome('invalid_response')
}

describe('shared upstream probe fixtures', () => {
    for (const fixture of probeFixtures.cases) {
        test(fixture.title, () => {
            const result = parseProtocolDocument(
                'UpstreamProbeOutcome',
                fixture.result,
            )
            const parsed: unknown = result
            expect(parsed).toEqual(fixture.result)
            expect(monitoringOutcome(result, fixture.expectedStatus)).toEqual(
                fixture.monitoring,
            )
        })
    }
})

describe('app HTTP SDK v1', () => {
    for (const fixture of httpFixtures.requests) {
        test(fixture.title, () => {
            const operation = fixture.operation as HttpOperationName
            if (!fixture.expected) {
                expect(() =>
                    prepareHttpRequest(operation, fixture.options),
                ).toThrow(ContractError)
                return
            }
            const { method, socket, path, headers, body } = prepareHttpRequest(
                operation,
                fixture.options,
            )
            const route: unknown = { method, socket, path }
            expect(route).toEqual(fixture.expected)
            const expectedHeaders: Record<string, string> = {}
            if (fixture.options.idempotencyKey)
                expectedHeaders['Idempotency-Key'] =
                    fixture.options.idempotencyKey
            if (fixture.options.resumeCursor)
                expectedHeaders['Last-Event-ID'] = fixture.options.resumeCursor
            expect(headers).toEqual(expectedHeaders)
            const payload: unknown = body
            expect(payload).toEqual(fixture.options.body)
        })
    }
    for (const fixture of httpFixtures.responses) {
        test(fixture.title, () => {
            const operation = fixture.operation as HttpOperationName
            const check = () =>
                parseHttpResponse(operation, fixture.status, fixture.body)
            if (!fixture.valid) {
                expect(check).toThrow(ContractError)
                return
            }
            const response = check()
            const payload: unknown = response.ok
                ? response.data
                : response.problem
            expect(payload).toEqual(fixture.body)
        })
    }
    for (const fixture of httpFixtures.events) {
        test(fixture.title, () => {
            const operation = fixture.operation as HttpOperationName
            const check = (): unknown => parseHttpEvent(operation, fixture.body)
            if (fixture.valid) expect(check()).toEqual(fixture.body)
            else expect(check).toThrow(ContractError)
        })
    }

    test('preserves the type of the selected HTTP response', () => {
        const result = parseHttpResponse('getAppReadiness', 200, {
            ready: true,
            protocolVersion: '1.0.0',
            providers: [],
        })
        if (!result.ok) throw new Error('Expected readiness.')
        expect(result.data.ready).toBe(true)
        expect(result.data.providers).toEqual([])
    })
})
