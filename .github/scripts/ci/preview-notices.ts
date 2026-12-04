import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { z } from 'zod'
import { shellFiles } from '../../../scripts/app-preview/assets.ts'

export const previewNoticeFile = 'THIRD_PARTY_NOTICES.txt'
export const previewPackageFiles = [...shellFiles, previewNoticeFile] as const

// The npm package declares MIT but omits the text. The upstream project added it at
// https://github.com/theKashey/react-remove-scroll-bar/blob/7301c160fda44cb8cf2b9fdfde61efad35736196/LICENSE
const scrollBarNotice = new URL(
    './third-party/react-remove-scroll-bar-2.3.8.txt',
    import.meta.url,
)

const licenseEntry = z.object({
    name: z.string().min(1),
    version: z.string().min(1),
    identifier: z.string().min(1).optional(),
    text: z.string().min(1).optional(),
})

const cssPackage = licenseEntry.pick({ name: true, version: true }).extend({
    license: z.string().min(1),
})

function parseJson(path: string): unknown {
    return JSON.parse(readFileSync(path, 'utf8'))
}

function normalizeText(text: string) {
    return text.replace(/\r\n?/gu, '\n').trim()
}

export function renderPreviewNotices(
    platform: string,
    output: string,
    revision: string,
) {
    // Vite reports the npm packages in the emitted JavaScript chunks.
    const js = z
        .array(licenseEntry)
        .min(1)
        .parse(parseJson(join(output, '.vite/licenses.json')))
    const entries = new Map(
        js.map((entry) => [`${entry.name}@${entry.version}`, entry]),
    )
    const scrollBar = entries.get('react-remove-scroll-bar@2.3.8')
    if (scrollBar?.identifier === 'MIT' && !scrollBar.text)
        scrollBar.text = normalizeText(readFileSync(scrollBarNotice, 'utf8'))
    const styles = readFileSync(join(platform, 'web/src/styles.css'), 'utf8')
    // The pinned stylesheet also imports CSS-only packages and Lilita One's font bytes.
    const cssPackages = new Set(['@fontsource/lilita-one'])
    for (const match of styles.matchAll(
        /^@import\s+['"]((?:@[a-z\d-]+\/)?[a-z\d-]+)(?=\/|['"])/gmu,
    )) {
        if (match[1]) cssPackages.add(match[1])
    }
    for (const identifier of cssPackages) {
        const directory = join(platform, 'node_modules', identifier)
        const { name, version, license } = cssPackage.parse(
            parseJson(join(directory, 'package.json')),
        )
        const files = readdirSync(directory)
            .filter((file) =>
                /^(?:licen[cs]e|copying|notice)(?:$|[.-])/iu.test(file),
            )
            .toSorted()
        const text = files
            .map((file) =>
                normalizeText(readFileSync(join(directory, file), 'utf8')),
            )
            .join('\n\n')
        const key = `${name}@${version}`
        if (!text)
            throw new Error(
                `Missing license text for ${key} in the preview stylesheet`,
            )
        entries.set(key, { name, version, identifier: license, text })
    }

    const missing = [...entries]
        .filter(([, entry]) => !entry.text)
        .map(([key]) => key)
    if (missing.length)
        throw new Error(
            `Missing preview license text for ${missing.join(', ')}`,
        )

    const sections = [
        `RentnerProxy app preview third-party notices\nPlatform source revision: ${revision}`,
    ]
    for (const key of [...entries.keys()].toSorted()) {
        const entry = entries.get(key)
        if (entry?.text) {
            const label = entry.identifier ? ` (${entry.identifier})` : ''
            sections.push(`${key}${label}\n\n${normalizeText(entry.text)}`)
        }
    }
    return `${sections.join('\n\n---\n\n')}\n`
}
