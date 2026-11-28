import { describe, expect, test } from 'bun:test'
import { contractVersion } from '../../contracts/v1/primitives.ts'
import {
    npmName,
    publishedCrates,
    sdkVersion,
} from '../../.github/scripts/release/check-versions.ts'

describe('release versions', () => {
    test('the contract, the crates and the npm package share one version', () => {
        expect(sdkVersion()).toBe(contractVersion)
    })

    test('crates are listed in dependency order', () => {
        expect(publishedCrates.map((crate) => crate.name)).toEqual([
            'rentnerproxy-artifacts',
            'rentnerproxy-app-contracts',
            'rentnerproxy-app-catalog',
            'rentnerproxy-app-pipeline',
            'rentnerproxy-app-runtime',
        ])
        expect(npmName).toBe('@rentnerproxy/app-contracts')
    })

    test('the publish script uses the same crate order', async () => {
        const script = await Bun.file(
            new URL(
                '../../.github/scripts/release/publish-crates.sh',
                import.meta.url,
            ),
        ).text()
        const listed = publishedCrates.map((crate) => crate.name)
        const positions = listed.map((name) => script.indexOf('    ' + name))
        expect(positions.every((position) => position >= 0)).toBe(true)
        expect(positions).toEqual(positions.toSorted((a, b) => a - b))
    })
})
