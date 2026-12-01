import { describe, expect, test } from 'bun:test'
import extensionFixtures from '../../contracts/v1/extension-fixtures.json'
import fixtures from '../../contracts/v1/fixtures.json'
import {
    checkUiExtensions,
    ContractError,
    parseAppManifest,
    validateAppUi,
} from '../../contracts/v1/index.ts'

const cases = [
    ...extensionFixtures.cases,
    ...extensionFixtures.resultPolicyCases,
]
type ExtensionCase = (typeof cases)[number] & {
    permissions?: string[]
    capabilities?: { id: string; scope: string }[]
    withoutUi?: boolean
    resultOnly?: boolean
    platformApi?: string
    response?: unknown
}

/** The manifest and OpenAPI document of one shared case, as the Rust tests build them too. */
function inputs(fixture: ExtensionCase) {
    const manifest: Record<string, unknown> & {
        requires: Record<string, unknown>
    } = structuredClone(fixtures.manifest)
    if (fixture.permissions) manifest.permissions = fixture.permissions
    if (fixture.capabilities) manifest.capabilities = fixture.capabilities
    manifest.requires.platformApi = fixture.platformApi ?? '>=1.1.0 <2.0.0'
    if (fixture.withoutUi) {
        delete manifest.ui
        delete manifest.requires.uiBridge
    }
    const api = structuredClone(extensionFixtures.api)
    if (fixture.resultOnly) {
        const path = '/app/v1/api/get-host-cells'
        const operation = api.paths[path]
        if (fixture.response !== undefined)
            Object.assign(operation.post, {
                responses: { '200': fixture.response },
            })
        Object.assign(api, { paths: { [path]: operation } })
    }
    if (fixture.extensions !== null)
        Object.assign(api, { 'x-rentnerproxy-extensions': fixture.extensions })
    return { manifest, api }
}

describe('checkUiExtensions', () => {
    for (const fixture of cases) {
        test(fixture.name, () => {
            const { manifest, api } = inputs(fixture)
            if (fixture.valid) {
                expect(checkUiExtensions(manifest, api)).toEqual(
                    fixture.extensions === null
                        ? undefined
                        : (fixture.extensions as never),
                )
                expect(validateAppUi(manifest, api)).toEqual(
                    parseAppManifest(manifest),
                )
                return
            }
            let error: unknown
            try {
                checkUiExtensions(manifest, api)
            } catch (caught) {
                error = caught
            }
            expect(error).toBeInstanceOf(ContractError)
            expect((error as ContractError).code).toBe('invalidExtensions')
            expect(() => validateAppUi(manifest, api)).toThrow(ContractError)
        })
    }

    test('rejects an invalid manifest before it reads the extensions', () => {
        const { api } = inputs(extensionFixtures.cases[0] as ExtensionCase)
        expect(() => checkUiExtensions({}, api)).toThrow(ContractError)
    })
})
