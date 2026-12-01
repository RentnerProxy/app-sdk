// Renders the machine-owned part of a GitHub release: the status while the release builds or
// after it failed, and the final notes with the packages, the merged pull requests and the
// contributors. Rendering is pure, so the tests cover it without the GitHub API.

import { npmName, uiNpmName } from './check-versions.ts'

export const REPOSITORY = 'RentnerProxy/app-sdk'
export const PRODUCT = 'RentnerProxy App SDK'
// Display order: the contract first, then the crates built on it.
export const CRATES = [
    'rentnerproxy-app-contracts',
    'rentnerproxy-app-catalog',
    'rentnerproxy-app-pipeline',
    'rentnerproxy-app-runtime',
    'rentnerproxy-artifacts',
] as const
export const START = '<!-- app-sdk:release:start -->'
export const END = '<!-- app-sdk:release:end -->'
// Marks final notes, so a late status update never replaces a completed release.
export const PUBLISHED = '<!-- app-sdk:release:published -->'

const TAG =
    /^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/

export interface ReleaseTag {
    tag: string
    version: string
    core: readonly [number, number, number]
    prerelease: readonly string[]
}

export interface Contributor {
    login: string
    id: number
    bot: boolean
}

export interface PullRequest {
    number: number
    title: string
    url: string
    labels: readonly string[]
    author: Contributor
}

export type ReleaseStatus = 'building' | 'failed'

export function releaseTag(tag: string): ReleaseTag {
    const match = TAG.exec(tag)
    if (!match || tag.length > 64) throw new Error('Invalid release tag')
    return {
        tag,
        version: tag.slice(1),
        core: [Number(match[1]), Number(match[2]), Number(match[3])],
        prerelease: match[4]?.split('.') ?? [],
    }
}

function compareIdentifiers(left: string, right: string): number {
    const leftNumber = /^[0-9]+$/.test(left)
    const rightNumber = /^[0-9]+$/.test(right)
    if (leftNumber && rightNumber) return Number(left) - Number(right)
    if (leftNumber !== rightNumber) return leftNumber ? -1 : 1
    return left < right ? -1 : left > right ? 1 : 0
}

/** Semantic version precedence: a pre-release sorts before its release. */
export function compareTags(left: ReleaseTag, right: ReleaseTag): number {
    for (let index = 0; index < 3; index += 1) {
        const difference = left.core[index] - right.core[index]
        if (difference) return difference
    }
    if (!left.prerelease.length || !right.prerelease.length)
        return right.prerelease.length - left.prerelease.length
    const length = Math.max(left.prerelease.length, right.prerelease.length)
    for (let index = 0; index < length; index += 1) {
        const leftPart = left.prerelease[index]
        const rightPart = right.prerelease[index]
        if (leftPart === undefined) return -1
        if (rightPart === undefined) return 1
        const difference = compareIdentifiers(leftPart, rightPart)
        if (difference) return difference
    }
    return 0
}

/**
 * The release to compare with: the highest lower version. A stable release compares with the
 * previous stable release, so its notes cover everything since then.
 */
export function previousTag(
    current: string,
    tags: readonly string[],
): string | undefined {
    const release = releaseTag(current)
    return tags
        .filter((tag) => TAG.test(tag))
        .map(releaseTag)
        .filter(
            (candidate) =>
                compareTags(candidate, release) < 0 &&
                (release.prerelease.length > 0 ||
                    candidate.prerelease.length === 0),
        )
        .toSorted(compareTags)
        .at(-1)?.tag
}

function revision(value: string): string {
    if (!/^[a-f0-9]{40}$/.test(value))
        throw new Error('Expected an immutable release media revision')
    return value
}

export function bannerUrl(
    commit: string,
    banner: 'building' | 'failed' | 'stable' | 'beta',
): string {
    return `https://raw.githubusercontent.com/${REPOSITORY}/${revision(commit)}/.github/assets/release-banners/${banner}-release-banner.png`
}

export function releaseTitle(tag: string): string {
    return `${PRODUCT} ${releaseTag(tag).tag}`
}

/** Replace the machine-owned block and keep anything a maintainer wrote around it. */
export function replacePresentation(body: string, content: string): string {
    const starts = body.split(START).length - 1
    const ends = body.split(END).length - 1
    if (starts === 0 && ends === 0) return body + (body ? '\n\n' : '') + content
    const start = body.indexOf(START)
    const end = body.indexOf(END)
    if (starts !== 1 || ends !== 1 || end < start)
        throw new Error('The machine-owned release notes are ambiguous')
    return body.slice(0, start) + content + body.slice(end + END.length)
}

export function renderStatus(input: {
    tag: string
    revision: string
    status: ReleaseStatus
    runUrl: string
}): string {
    const { tag } = releaseTag(input.tag)
    if (
        !/^https:\/\/github\.com\/RentnerProxy\/app-sdk\/actions\/runs\/[1-9][0-9]*(?:\/attempts\/[1-9][0-9]*)?$/.test(
            input.runUrl,
        )
    )
        throw new Error('Expected the official release workflow URL')
    const building = input.status === 'building'
    return [
        START,
        building
            ? `![New Version is Building](${bannerUrl(input.revision, 'building')})`
            : `![Release Failed](${bannerUrl(input.revision, 'failed')})`,
        '',
        building ? '# 🚧 New Version is Building' : '# ⚠️ Release Failed',
        '',
        building
            ? `**${PRODUCT} \`${tag}\` is building and being verified.**`
            : `**${PRODUCT} \`${tag}\` was not published completely.**`,
        '',
        building
            ? 'The crates, the npm package and the complete release notes will appear here as soon as all checks and publication succeed.'
            : 'A check or publication step failed. Packages that were already published stay available; rerunning the failed jobs publishes the rest and completes this release.',
        '',
        building
            ? `[Follow the release build](${input.runUrl})`
            : `[Open the failed release run](${input.runUrl})`,
        END,
    ].join('\n')
}

type Category =
    | 'breaking'
    | 'security'
    | 'features'
    | 'fixes'
    | 'performance'
    | 'dependencies'
    | 'automation'
    | 'documentation'
    | 'other'

const CATEGORIES: readonly [Category, string][] = [
    ['breaking', '💥 Breaking Changes'],
    ['security', '🔒 Security'],
    ['features', '✨ New Features'],
    ['fixes', '🐛 Bug Fixes'],
    ['performance', '⚡ Performance'],
    ['dependencies', '📦 Dependencies'],
    ['automation', '🧪 Tests & CI'],
    ['documentation', '📚 Documentation'],
    ['other', '🛠 Other Changes'],
]

const CONVENTIONAL = /^([a-z]+)(?:\(([^)]*)\))?(!)?:\s*(.+)$/

/** Sort a pull request by its Conventional Commit title and its labels. */
export function category(pr: PullRequest): Category {
    const match = CONVENTIONAL.exec(pr.title)
    if (match?.[3]) return 'breaking'
    if (pr.labels.includes('security')) return 'security'
    if (pr.labels.includes('dependencies') || match?.[2] === 'deps')
        return 'dependencies'
    switch (match?.[1]) {
        case 'feat':
            return 'features'
        case 'fix':
            return 'fixes'
        case 'perf':
            return 'performance'
        case 'ci':
        case 'test':
        case 'build':
            return 'automation'
        case 'docs':
            return 'documentation'
        default:
            return 'other'
    }
}

/** The description of a Conventional Commit title, starting with a capital letter. */
export function changeTitle(title: string): string {
    const description = CONVENTIONAL.exec(title)?.[4] ?? title
    const text = description.charAt(0).toUpperCase() + description.slice(1)
    // Titles are untrusted text: keep inline code, but no HTML or Markdown structure.
    return text.replace(/[\\*_[\]<>|]/g, (character) => `\\${character}`)
}

function longDate(date: Date): string {
    return new Intl.DateTimeFormat('en-GB', {
        day: 'numeric',
        month: 'long',
        year: 'numeric',
        timeZone: 'UTC',
    }).format(date)
}

function packagesSection(version: string): string[] {
    const crateRows = CRATES.map(
        (crate) =>
            `| 🦀 **${crate}** | [crates.io](https://crates.io/crates/${crate}/${version}) · [docs.rs](https://docs.rs/${crate}/${version}) | \`cargo add ${crate}@${version}\` |`,
    )
    const npmRows = [npmName, uiNpmName].map(
        (name) =>
            `| 📜 **${name}** | [npm](https://www.npmjs.com/package/${name}/v/${version}) | \`npm install ${name}@${version}\` |`,
    )
    return [
        '## 📦 Packages',
        '',
        '| Package | Registry | Install |',
        '| --- | --- | --- |',
        ...crateRows,
        ...npmRows,
        '',
        'The workflow publishes every package through trusted publishing. Both npm packages include provenance statements. The release assets contain the JSON Schema, the OpenAPI document, the packages and `SHA256SUMS`.',
    ]
}

function changesSection(
    pullRequests: readonly PullRequest[],
    previous: string | undefined,
): string[] {
    const lines: string[] = []
    if (!previous)
        lines.push(
            '## 🎉 Initial Release',
            '',
            'The first release of the RentnerProxy app contract as standalone crates and npm package.',
            '',
        )
    for (const [key, title] of CATEGORIES) {
        const entries = pullRequests.filter((pr) => category(pr) === key)
        if (!entries.length) continue
        lines.push(`## ${title}`, '')
        for (const pr of entries)
            lines.push(
                `- **${changeTitle(pr.title)}** [#${pr.number}](${pr.url})`,
            )
        lines.push('')
    }
    if (!pullRequests.length)
        lines.push(
            previous
                ? `_No pull requests were merged since \`${previous}\`._`
                : '_No pull requests were merged yet._',
            '',
        )
    return lines
}

function contributorsSection(pullRequests: readonly PullRequest[]): string[] {
    const seen = new Map<string, Contributor>()
    for (const { author } of pullRequests)
        if (!author.bot && !seen.has(author.login))
            seen.set(author.login, author)
    if (!seen.size) return []
    return [
        '## 🙌 Contributors',
        '',
        '<p>',
        ...[...seen.values()].map(
            ({ login, id }) =>
                `<a href="https://github.com/${login}" title="@${login}"><img src="https://avatars.githubusercontent.com/u/${id}?s=96&v=4" width="48" height="48" alt="@${login}"></a>`,
        ),
        '</p>',
        '',
    ]
}

export function renderNotes(input: {
    tag: string
    revision: string
    publishedAt: Date
    previous: string | undefined
    pullRequests: readonly PullRequest[]
}): string {
    const release = releaseTag(input.tag)
    const prerelease = release.prerelease.length > 0
    const major = release.core[0]
    const newMajor =
        input.previous !== undefined &&
        releaseTag(input.previous).core[0] !== major
    const fullChangelog = input.previous
        ? `**Full Changelog:** [${input.previous}...${release.tag}](https://github.com/${REPOSITORY}/compare/${input.previous}...${release.tag})`
        : `**Full Changelog:** [${release.tag}](https://github.com/${REPOSITORY}/commits/${release.tag})`
    return [
        START,
        PUBLISHED,
        `![${PRODUCT} ${prerelease ? 'Pre-Release' : 'Release'}](${bannerUrl(input.revision, prerelease ? 'beta' : 'stable')})`,
        '',
        `# ${prerelease ? '🧪' : '🚀'} ${PRODUCT} \`${release.tag}\``,
        '',
        `> **${prerelease ? 'Pre-Release' : 'Stable Release'}** · Published **${longDate(input.publishedAt)}**`,
        '>',
        `> Contract version \`${release.version}\` for RentnerProxy apps, the platform and the marketplace.`,
        '>',
        prerelease
            ? '> Test build of the next contract version. Not intended for production apps.'
            : newMajor
              ? `> ⚠️ New contract major version ${major}. Read the breaking changes before upgrading.`
              : '> Review the package and contract changes below before upgrading.',
        '',
        '---',
        '',
        ...packagesSection(release.version),
        '',
        '---',
        '',
        ...changesSection(input.pullRequests, input.previous),
        ...contributorsSection(input.pullRequests),
        fullChangelog,
        END,
    ].join('\n')
}
