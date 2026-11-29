import { describe, expect, test } from 'bun:test'
import extensionFixtures from '../../contracts/v1/extension-fixtures.json'
import fixtures from '../../contracts/v1/fixtures.json'
import { checkUiExtensions, ContractError } from '../../contracts/v1/index.ts'

type ExtensionCase = (typeof extensionFixtures.cases)[number] & {
    permissions?: string[]
    capabilities?: { id: string; scope: string }[]
    withoutUi?: boolean
}

/** The manifest and OpenAPI document of one shared case, as the Rust tests build them too. */
function inputs(fixture: ExtensionCase) {
    const manifest: Record<string, unknown> & {
        requires: Record<string, unknown>
    } = structuredClone(fixtures.manifest)
    if (fixture.permissions) manifest.permissions = fixture.permissions
    if (fixture.capabilities) manifest.capabilities = fixture.capabilities
    if (fixture.withoutUi) {
        delete manifest.ui
        delete manifest.requires.uiBridge
    }
    const api: Record<string, unknown> = structuredClone(extensionFixtures.api)
    if (fixture.extensions !== null)
        api['x-rentnerproxy-extensions'] = fixture.extensions
    return { manifest, api }
}

describe('checkUiExtensions', () => {
    for (const fixture of extensionFixtures.cases as ExtensionCase[]) {
        test(fixture.name, () => {
            const { manifest, api } = inputs(fixture)
            if (fixture.valid) {
                expect(checkUiExtensions(manifest, api)).toEqual(
                    fixture.extensions === null
                        ? undefined
                        : (fixture.extensions as never),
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
        })
    }

    test('rejects an invalid manifest before it reads the extensions', () => {
        const { api } = inputs(extensionFixtures.cases[0] as ExtensionCase)
        expect(() => checkUiExtensions({}, api)).toThrow(ContractError)
    })
})
