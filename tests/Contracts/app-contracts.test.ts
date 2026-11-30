import { describe, expect, test } from 'bun:test'
import fixtures from '../../contracts/v1/fixtures.json'
import {
    catalogIconPath,
    catalogIconTarget,
    checkApprovalBinding,
    checkManifestCompatibility,
    checkPublicationBinding,
    contractVersion,
    ContractError,
    currentProtocolVersion,
    negotiateVersions,
    packageDownloadUrl,
    packageReleaseAssets,
    parseAppManifest,
    parseCandidate,
    parseCatalog,
} from '../../contracts/v1/index.ts'
import * as schemas from '../../contracts/v1/public-schemas.ts'

function documents(profile = fixtures.profiles[0]) {
    const manifest = {
        ...structuredClone(fixtures.manifest),
        id: 'rentnerproxy.' + profile.profile,
        display: { ...fixtures.manifest.display, name: profile.name },
        providers: [profile.profile],
        capabilities: profile.capabilities,
        requires: {
            ...fixtures.manifest.requires,
            engineCapabilities: profile.engineCapabilities,
        },
    }
    const release = {
        ...fixtures.records.release,
        appId: manifest.id,
        packages: fixtures.targets.map(({ target, ...artifact }) => ({
            ...artifact,
            manifest: { ...structuredClone(manifest), target },
        })),
    }
    const candidate = { ...fixtures.records.candidate, release }
    return {
        manifest: structuredClone(manifest),
        environment: structuredClone(fixtures.environment),
        candidate: structuredClone(candidate),
        approval: structuredClone({ ...fixtures.records.approval, candidate }),
        receipt: structuredClone({ ...fixtures.records.receipt, release }),
        catalog: structuredClone({
            ...fixtures.records.catalog,
            releases: [release],
        }),
    }
}

function member(document: object, path: string) {
    const parts = path.slice(1).split('/')
    const key = parts.pop()!
    const holder = parts.reduce<Record<string, unknown>>(
        (value, name) => value[name] as Record<string, unknown>,
        document as Record<string, unknown>,
    )
    return { holder, key }
}

function applyMutation(
    docs: object,
    fixture: {
        path: string
        remove?: boolean
        copyFrom?: string
        value?: unknown
    },
) {
    const { holder, key } = member(docs, fixture.path)
    if (fixture.remove) {
        if (Array.isArray(holder)) holder.splice(Number(key), 1)
        else delete holder[key]
    } else if (fixture.copyFrom) {
        const source = member(docs, fixture.copyFrom)
        holder[key] = structuredClone(source.holder[source.key])
    } else {
        holder[key] = structuredClone(fixture.value)
    }
}

function environment(version: string) {
    return {
        ...fixtures.environment,
        platformApi: version,
        appProtocol: version,
        uiBridge: version,
    }
}

function requiring(minimum: string) {
    const range = '>=' + minimum + ' <2.0.0'
    return {
        ...structuredClone(fixtures.manifest),
        requires: {
            ...fixtures.manifest.requires,
            platformApi: range,
            appProtocol: range,
            uiBridge: range,
        },
    }
}

describe('stable v1 app contract', () => {
    test('uses the stable contract version', () => {
        expect(contractVersion).toBe('1.8.1')
    })

    describe('protocol version negotiation', () => {
        test('advertises protocol 1.3.0 while the contract is 1.7.0', () => {
            expect(currentProtocolVersion).toBe('1.3.0')
            expect(contractVersion).not.toBe(currentProtocolVersion)
        })

        test('runs an app that requires 1.0.0 or newer on a 1.0.0 and a 1.1.0 platform', () => {
            const manifest = requiring('1.0.0')
            for (const version of ['1.0.0', '1.1.0', currentProtocolVersion])
                expect(
                    checkManifestCompatibility(manifest, environment(version))
                        .id,
                ).toBe(manifest.id)
        })

        test('refuses an app that requires 1.1.0 on a 1.0.0 platform and accepts it on 1.1.0', () => {
            const manifest = requiring('1.1.0')
            expect(() =>
                checkManifestCompatibility(manifest, environment('1.0.0')),
            ).toThrow(ContractError)
            expect(
                checkManifestCompatibility(manifest, environment('1.1.0')).id,
            ).toBe(manifest.id)
            // Each negotiated version is checked alone: a 1.0.0 UI bridge fails the app.
            expect(() =>
                checkManifestCompatibility(manifest, {
                    ...environment('1.1.0'),
                    platformApi: '1.0.0',
                }),
            ).toThrow(ContractError)
        })

        test('refuses an app that is capped below the platform version', () => {
            const manifest = {
                ...requiring('1.0.0'),
                requires: {
                    ...requiring('1.0.0').requires,
                    platformApi: '>=1.0.0 <1.1.0',
                },
            }
            checkManifestCompatibility(manifest, environment('1.0.0'))
            expect(() =>
                checkManifestCompatibility(manifest, environment('1.1.0')),
            ).toThrow(ContractError)
        })
    })

    test('exports the Zod schemas behind the validators', () => {
        expect(schemas.appManifest.parse(fixtures.manifest)).toEqual(
            parseAppManifest(fixtures.manifest),
        )
        expect(schemas.commit.safeParse('a'.repeat(40)).success).toBe(true)
        expect(schemas.commit.safeParse('A'.repeat(40)).success).toBe(false)
        expect(schemas.target.options).toEqual(['linux-amd64', 'linux-arm64'])
    })

    for (const profile of fixtures.profiles) {
        test(
            'publishes ' + profile.profile + ' packages on both architectures',
            () => {
                const docs = documents(profile)
                const approved = checkApprovalBinding(
                    docs.candidate,
                    docs.approval,
                )
                const { release } = checkPublicationBinding(
                    docs.approval,
                    docs.receipt,
                    docs.catalog,
                )
                expect(release).toEqual(approved)
                for (const { target } of fixtures.targets) {
                    const artifact = release.packages.find(
                        ({ manifest }) => manifest.target === target,
                    )!
                    const manifest = checkManifestCompatibility(
                        artifact.manifest,
                        {
                            ...docs.environment,
                            target,
                            engineCapabilities: profile.engineCapabilities,
                        },
                    )
                    expect(manifest.id).toBe(release.appId)
                    expect<string[]>(manifest.providers).toEqual([
                        profile.profile,
                    ])
                    expect<string>(manifest.target).toBe(target)
                }
            },
        )
    }

    test('resolves a validated catalog without a Marketplace session', () => {
        const docs = documents()
        const release = checkApprovalBinding(docs.candidate, docs.approval)
        const catalog = parseCatalog(docs.catalog)
        expect(
            checkPublicationBinding(docs.approval, docs.receipt, docs.catalog)
                .release,
        ).toEqual(release)
        const selected = catalog.releases[0]
        const arm64 = selected.packages.find(
            ({ manifest }) => manifest.target === 'linux-arm64',
        )!
        expect(packageDownloadUrl(arm64)).toBe(fixtures.published.downloadUrl)
        expect(catalogIconPath(selected.icon!)).toBe(
            fixtures.published.iconPath,
        )
        expect(arm64.archive.sha256).toBe(fixtures.published.archiveSha256)
        expect(arm64.archive.sizeBytes).toBe(
            fixtures.published.archiveSizeBytes,
        )
        expect(arm64.manifestSha256).toBe(fixtures.published.manifestSha256)
        expect(packageReleaseAssets(arm64)).toEqual({
            archive: {
                url: fixtures.published.downloadUrl,
                sha256: fixtures.published.archiveSha256,
                sizeBytes: fixtures.published.archiveSizeBytes,
            },
            manifestSha256: fixtures.published.manifestSha256,
            sbom: fixtures.published.sbom,
            provenance: fixtures.published.provenance,
        })
        expect(catalogIconTarget(selected.icon!)).toEqual({
            path: fixtures.published.iconPath,
            sha256: fixtures.published.iconSha256,
            sizeBytes: fixtures.published.iconSizeBytes,
        })
        expect(
            catalog.releases.some(({ version }) => version === '0.0.9'),
        ).toBe(false)
    })

    test('reordering object keys preserves an approval', () => {
        const { candidate, approval } = documents()
        const reordered = Object.fromEntries(
            Object.entries(candidate).toReversed(),
        )
        expect(checkApprovalBinding(reordered, approval).appId).toBe(
            fixtures.manifest.id,
        )
    })

    test('accepts only an opaque approver identity and keeps account data out of app metadata', () => {
        const docs = documents()
        const account = {
            email: 'reviewer@example.test',
            username: 'reviewer',
            sessionHash: 'synthetic-authentication-marker',
        }
        const release = checkApprovalBinding(docs.candidate, docs.approval)
        for (const value of Object.values(account))
            expect(JSON.stringify(release)).not.toContain(value)
        expect(() => parseAppManifest({ ...docs.manifest, account })).toThrow(
            ContractError,
        )
        expect(() => parseCandidate({ ...docs.candidate, account })).toThrow(
            ContractError,
        )
        expect(() =>
            checkApprovalBinding(docs.candidate, {
                ...docs.approval,
                actor: account,
            }),
        ).toThrow(ContractError)
    })

    for (const fixture of fixtures.cases) {
        test(fixture.name, () => {
            const docs = documents()
            applyMutation(docs, fixture)
            for (const mutation of fixture.also ?? [])
                applyMutation(docs, mutation)
            const checks: Record<string, () => unknown> = {
                manifest: () => parseAppManifest(docs.manifest),
                compatibility: () =>
                    checkManifestCompatibility(docs.manifest, docs.environment),
                candidate: () => parseCandidate(docs.candidate),
                approval: () =>
                    checkApprovalBinding(docs.candidate, docs.approval),
                publication: () =>
                    checkPublicationBinding(
                        docs.approval,
                        docs.receipt,
                        docs.catalog,
                    ),
                catalog: () => parseCatalog(docs.catalog),
            }
            let code: string | undefined
            try {
                checks[fixture.check]()
            } catch (error: unknown) {
                if (!(error instanceof ContractError)) throw error
                code = error.code
            }
            expect(code).toBe(fixture.error)
        })
    }
})

describe('protocol version negotiation', () => {
    for (const fixture of fixtures.negotiation) {
        test(fixture.name, () => {
            const run = () =>
                negotiateVersions(fixture.requires, fixture.offered)
            if (fixture.negotiated === null) expect(run).toThrow(ContractError)
            else expect(run()).toEqual(fixture.negotiated)
        })
    }

    test('negotiates the lower bound of the range and nothing newer', () => {
        expect(
            negotiateVersions(
                requiring('1.0.0').requires,
                environment('1.1.0'),
            ),
        ).toEqual({
            platformApi: '1.0.0',
            appProtocol: '1.0.0',
            uiBridge: '1.0.0',
        })
        expect(() =>
            negotiateVersions(
                requiring('1.2.0').requires,
                environment('1.1.0'),
            ),
        ).toThrow(ContractError)
    })

    test('gives an app the protocol 1.2.0 only when it requires it', () => {
        const offer = environment(currentProtocolVersion)
        expect(negotiateVersions(requiring('1.1.0').requires, offer)).toEqual({
            platformApi: '1.1.0',
            appProtocol: '1.1.0',
            uiBridge: '1.1.0',
        })
        expect(negotiateVersions(requiring('1.2.0').requires, offer)).toEqual({
            platformApi: '1.2.0',
            appProtocol: '1.2.0',
            uiBridge: '1.2.0',
        })
    })
})
