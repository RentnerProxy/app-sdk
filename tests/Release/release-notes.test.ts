import { describe, expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { publishedCrates } from '../../.github/scripts/release/check-versions.ts'
import {
    CRATES,
    END,
    PUBLISHED,
    START,
    type PullRequest,
    category,
    changeTitle,
    previousTag,
    releaseTag,
    renderNotes,
    renderStatus,
    replacePresentation,
} from '../../.github/scripts/release/release-notes.ts'

const revision = 'a'.repeat(40)
const runUrl = 'https://github.com/RentnerProxy/app-sdk/actions/runs/42'
const kevin = { login: 'RentnerKev', id: 131619569, bot: false }
const dependabot = { login: 'dependabot[bot]', id: 49699333, bot: true }

function pr(number: number, title: string, labels: string[] = []): PullRequest {
    return {
        number,
        title,
        url: `https://github.com/RentnerProxy/app-sdk/pull/${number}`,
        labels,
        author: labels.includes('dependencies') ? dependabot : kevin,
    }
}

describe('release tags', () => {
    test('accept semantic version tags only', () => {
        expect(releaseTag('v1.2.3').core).toEqual([1, 2, 3])
        expect(releaseTag('v2.0.0-rc.1').prerelease).toEqual(['rc', '1'])
        for (const tag of [
            '1.2.3',
            'v01.2.3',
            'v1.2',
            'v1.2.3-',
            'v1.2.3+meta',
        ])
            expect(() => releaseTag(tag)).toThrow('Invalid release tag')
    })

    test('compare a stable release with the previous stable release', () => {
        const tags = [
            'v1.0.0',
            'v1.1.0-beta.1',
            'v1.1.0-beta.2',
            'v0.9.0',
            'latest',
        ]
        expect(previousTag('v1.1.0', tags)).toBe('v1.0.0')
        expect(previousTag('v1.1.0-beta.2', tags)).toBe('v1.1.0-beta.1')
        expect(previousTag('v1.1.0-beta.10', [...tags, 'v1.1.0-beta.9'])).toBe(
            'v1.1.0-beta.9',
        )
        expect(previousTag('v1.0.0', ['v1.0.0'])).toBeUndefined()
    })
})

describe('release status', () => {
    test('shows the building and the failure banner with the run link', () => {
        const building = renderStatus({
            tag: 'v1.1.0',
            revision,
            status: 'building',
            runUrl,
        })
        expect(building.startsWith(START)).toBe(true)
        expect(building.endsWith(END)).toBe(true)
        expect(building).toContain(
            `/${revision}/.github/assets/release-banners/building-release-banner.png`,
        )
        expect(building).toContain('# 🚧 New Version is Building')
        expect(building).toContain(`[Follow the release build](${runUrl})`)

        const failed = renderStatus({
            tag: 'v1.1.0',
            revision,
            status: 'failed',
            runUrl,
        })
        expect(failed).toContain('failed-release-banner.png')
        expect(failed).toContain('# ⚠️ Release Failed')
        expect(failed).not.toContain(PUBLISHED)
    })

    test('links only to runs of this repository and immutable banners', () => {
        expect(() =>
            renderStatus({
                tag: 'v1.1.0',
                revision,
                status: 'building',
                runUrl: 'https://github.com/someone/else/actions/runs/1',
            }),
        ).toThrow('official release workflow URL')
        expect(() =>
            renderStatus({
                tag: 'v1.1.0',
                revision: 'main',
                status: 'failed',
                runUrl,
            }),
        ).toThrow('immutable release media revision')
    })

    test('keeps maintainer text around the machine-owned block', () => {
        const status = renderStatus({
            tag: 'v1.1.0',
            revision,
            status: 'building',
            runUrl,
        })
        expect(replacePresentation('', status)).toBe(status)
        const body = replacePresentation('Intro', status)
        expect(body).toBe(`Intro\n\n${status}`)
        expect(replacePresentation(`${body}\nOutro`, 'NEW')).toBe(
            'Intro\n\nNEW\nOutro',
        )
        expect(() =>
            replacePresentation(`${START}${START}${END}`, 'x'),
        ).toThrow('ambiguous')
    })
})

describe('release notes', () => {
    test('sort pull requests by their Conventional Commit title and labels', () => {
        expect(category(pr(1, 'feat: add a schema export'))).toBe('features')
        expect(category(pr(2, 'fix(core): reject empty tags'))).toBe('fixes')
        expect(category(pr(3, 'feat!: drop the v0 manifest'))).toBe('breaking')
        expect(category(pr(4, 'chore(deps): Bump zod', ['dependencies']))).toBe(
            'dependencies',
        )
        expect(category(pr(5, 'ci: cache the toolchain'))).toBe('automation')
        expect(category(pr(6, 'fix: patch a parser', ['security']))).toBe(
            'security',
        )
        expect(category(pr(7, 'Release preparation'))).toBe('other')
    })

    test('turn titles into safe, readable entries', () => {
        expect(changeTitle('feat(npm): export the `schemas` entry')).toBe(
            'Export the `schemas` entry',
        )
        expect(changeTitle('fix: escape <b>*bold*</b> [links]')).toBe(
            'Escape \\<b\\>\\*bold\\*\\</b\\> \\[links\\]',
        )
    })

    test('render packages, changes, contributors and the comparison', () => {
        const notes = renderNotes({
            tag: 'v1.9.0',
            revision,
            publishedAt: new Date('2026-11-28T12:00:00Z'),
            previous: 'v1.8.1',
            pullRequests: [
                pr(3, 'feat: export the Zod schemas'),
                pr(2, 'chore(deps): Bump jsonschema', ['dependencies']),
            ],
        })
        expect(notes.startsWith(`${START}\n${PUBLISHED}`)).toBe(true)
        expect(notes).toContain('stable-release-banner.png')
        expect(notes).toContain('# 🚀 RentnerProxy App SDK `v1.9.0`')
        expect(notes).toContain(
            '> **Stable Release** · Published **28 November 2026**',
        )
        expect(notes).toContain(
            'Review the package and contract changes below before upgrading.',
        )
        expect(notes).toContain('`cargo add rentnerproxy-app-contracts@1.9.0`')
        expect(notes).toContain(
            '`npm install @rentnerproxy/app-contracts@1.9.0`',
        )
        expect(notes).toContain('`npm install @rentnerproxy/app-ui@1.9.0`')
        expect(notes).toContain(
            '## ✨ New Features\n\n- **Export the Zod schemas** [#3](https://github.com/RentnerProxy/app-sdk/pull/3)',
        )
        expect(notes).toContain('## 📦 Dependencies\n\n- **Bump jsonschema**')
        expect(notes).toContain('title="@RentnerKev"')
        expect(notes).not.toContain('dependabot')
        expect(notes).toContain(
            '[v1.8.1...v1.9.0](https://github.com/RentnerProxy/app-sdk/compare/v1.8.1...v1.9.0)',
        )
        expect(notes.endsWith(END)).toBe(true)
    })

    test('mark pre-releases, new major versions and the initial release', () => {
        const at = new Date('2026-11-28T00:00:00Z')
        const beta = renderNotes({
            tag: 'v1.2.0-beta.1',
            revision,
            publishedAt: at,
            previous: 'v1.1.0',
            pullRequests: [],
        })
        expect(beta).toContain('beta-release-banner.png')
        expect(beta).toContain('# 🧪 RentnerProxy App SDK `v1.2.0-beta.1`')
        expect(beta).toContain('Not intended for production apps.')
        expect(beta).toContain('_No pull requests were merged since `v1.1.0`._')
        expect(beta).not.toContain('## 🙌 Contributors')

        const major = renderNotes({
            tag: 'v2.0.0',
            revision,
            publishedAt: at,
            previous: 'v1.4.0',
            pullRequests: [],
        })
        expect(major).toContain('New contract major version 2.')

        const initial = renderNotes({
            tag: 'v1.0.0',
            revision,
            publishedAt: at,
            previous: undefined,
            pullRequests: [pr(1, 'feat: import the contract')],
        })
        expect(initial).toContain('## 🎉 Initial Release')
        expect(initial).toContain(
            '[v1.0.0](https://github.com/RentnerProxy/app-sdk/commits/v1.0.0)',
        )
    })

    test('list exactly the published crates', () => {
        expect(CRATES.toSorted()).toEqual(
            publishedCrates.map((crate) => crate.name).toSorted(),
        )
    })

    test('ship every banner the release links to', () => {
        const signature = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]
        for (const banner of ['building', 'failed', 'stable', 'beta']) {
            const image = readFileSync(
                new URL(
                    `../../.github/assets/release-banners/${banner}-release-banner.png`,
                    import.meta.url,
                ),
            )
            expect([...image.subarray(0, 8)]).toEqual(signature)
        }
    })
})
