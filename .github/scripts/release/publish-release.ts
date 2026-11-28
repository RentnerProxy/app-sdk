// Keeps the GitHub release of the pushed tag in step with the release workflow:
//   building        create the release, or update it, with the building banner
//   failed          show the failure banner until a rerun completes the release
//   notes <file>    render the final notes from the merged pull requests into a file
//   finish <file>   publish those notes as the release body and mark the release latest
import { readFileSync, writeFileSync } from 'node:fs'
import {
    GitHubRequestError,
    arrayPages,
    commitSha,
    createGitHubRequest,
    record,
    repositoryName,
} from '../automation/github.ts'
import type { GitHubRequest } from '../automation/Types/pr-maintenance.types.ts'
import {
    END,
    PUBLISHED,
    REPOSITORY,
    START,
    type PullRequest,
    type ReleaseStatus,
    previousTag,
    releaseTag,
    releaseTitle,
    renderNotes,
    renderStatus,
    replacePresentation,
} from './release-notes.ts'

const prefix = `/repos/${repositoryName(REPOSITORY)}`

function text(value: unknown, name: string): string {
    if (typeof value !== 'string' || !value) throw new Error(`Missing ${name}`)
    return value
}

async function findRelease(request: GitHubRequest, tag: string) {
    try {
        return record(
            await request(
                'GET',
                `${prefix}/releases/tags/${encodeURIComponent(tag)}`,
            ),
        )
    } catch (error) {
        if (error instanceof GitHubRequestError && error.status === 404)
            return undefined
        throw error
    }
}

async function showStatus(
    request: GitHubRequest,
    tag: string,
    revision: string,
    status: ReleaseStatus,
    runUrl: string,
) {
    const content = renderStatus({ tag, revision, status, runUrl })
    const existing = await findRelease(request, tag)
    if (!existing) {
        await request('POST', `${prefix}/releases`, {
            tag_name: tag,
            name: releaseTitle(tag),
            body: content,
            draft: false,
            prerelease: releaseTag(tag).prerelease.length > 0,
            make_latest: 'false',
        })
        return
    }
    const body = typeof existing.body === 'string' ? existing.body : ''
    if (body.includes(PUBLISHED)) {
        console.log(`${tag} is already published; keeping its notes.`)
        return
    }
    await request('PATCH', `${prefix}/releases/${Number(existing.id)}`, {
        body: replacePresentation(body, content),
    })
}

function pullRequest(value: unknown): PullRequest | undefined {
    const pr = record(value)
    const base = record(pr.base)
    if (typeof pr.merged_at !== 'string' || base.ref !== 'main')
        return undefined
    const user = record(pr.user)
    return {
        number: Number(pr.number),
        title: text(pr.title, 'pull request title'),
        url: text(pr.html_url, 'pull request URL'),
        labels: Array.isArray(pr.labels)
            ? pr.labels.map((label) => text(record(label).name, 'label name'))
            : [],
        author: {
            login: text(user.login, 'author login'),
            id: Number(user.id),
            bot: user.type === 'Bot' || String(user.login).endsWith('[bot]'),
        },
    }
}

async function releaseCommits(
    request: GitHubRequest,
    tag: string,
    previous: string | undefined,
): Promise<string[]> {
    if (!previous)
        return (
            await arrayPages(
                request,
                `${prefix}/commits?sha=${encodeURIComponent(tag)}`,
            )
        ).map((commit) => commitSha(record(commit).sha))
    const commits: string[] = []
    for (let page = 1; page <= 30; page += 1) {
        const comparison = record(
            // eslint-disable-next-line no-await-in-loop -- pagination stops on the first short page
            await request(
                'GET',
                `${prefix}/compare/${encodeURIComponent(previous)}...${encodeURIComponent(tag)}?per_page=100&page=${page}`,
            ),
        )
        if (!Array.isArray(comparison.commits))
            throw new Error('Invalid GitHub comparison')
        commits.push(
            ...comparison.commits.map((commit) =>
                commitSha(record(commit).sha),
            ),
        )
        if (comparison.commits.length < 100) return commits
    }
    throw new Error('GitHub comparison pagination limit exceeded')
}

async function mergedPullRequests(
    request: GitHubRequest,
    commits: readonly string[],
): Promise<PullRequest[]> {
    const found = new Map<number, PullRequest>()
    for (const commit of commits) {
        // eslint-disable-next-line no-await-in-loop -- few commits per release; keeps API use gentle
        const pulls = await request('GET', `${prefix}/commits/${commit}/pulls`)
        if (!Array.isArray(pulls)) throw new Error('Invalid GitHub pull list')
        for (const value of pulls) {
            const pr = pullRequest(value)
            if (pr && !found.has(pr.number)) found.set(pr.number, pr)
        }
    }
    return [...found.values()].toSorted(
        (left, right) => left.number - right.number,
    )
}

async function writeNotes(
    request: GitHubRequest,
    tag: string,
    revision: string,
    file: string,
) {
    const tags = (await arrayPages(request, `${prefix}/tags`)).map((entry) =>
        text(record(entry).name, 'tag name'),
    )
    const previous = previousTag(tag, tags)
    const pullRequests = await mergedPullRequests(
        request,
        await releaseCommits(request, tag, previous),
    )
    writeFileSync(
        file,
        renderNotes({
            tag,
            revision,
            publishedAt: new Date(),
            previous,
            pullRequests,
        }) + '\n',
    )
}

async function finish(request: GitHubRequest, tag: string, file: string) {
    const content = readFileSync(file, 'utf8').trim()
    if (!content.startsWith(START) || !content.endsWith(END))
        throw new Error('Expected rendered release notes')
    const existing = await findRelease(request, tag)
    if (!existing) throw new Error(`The release ${tag} does not exist`)
    const prerelease = releaseTag(tag).prerelease.length > 0
    await request('PATCH', `${prefix}/releases/${Number(existing.id)}`, {
        name: releaseTitle(tag),
        body: replacePresentation(
            typeof existing.body === 'string' ? existing.body : '',
            content,
        ),
        draft: false,
        prerelease,
        make_latest: prerelease ? 'false' : 'true',
    })
}

if (import.meta.main) {
    const [mode, file] = process.argv.slice(2)
    if (process.env.GITHUB_REPOSITORY !== REPOSITORY)
        throw new Error(`Releases are published only from ${REPOSITORY}`)
    const tag = releaseTag(text(process.env.RELEASE_TAG, 'RELEASE_TAG')).tag
    const revision = commitSha(process.env.GITHUB_SHA)
    const request = createGitHubRequest(
        REPOSITORY,
        text(process.env.GH_TOKEN, 'GH_TOKEN'),
    )
    const runUrl = `https://github.com/${REPOSITORY}/actions/runs/${text(process.env.GITHUB_RUN_ID, 'GITHUB_RUN_ID')}`
    if (mode === 'building' || mode === 'failed')
        await showStatus(request, tag, revision, mode, runUrl)
    else if (mode === 'notes' && file)
        await writeNotes(request, tag, revision, file)
    else if (mode === 'finish' && file) await finish(request, tag, file)
    else
        throw new Error(
            'Usage: publish-release.ts building|failed|notes <file>|finish <file>',
        )
}
