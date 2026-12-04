import { execFileSync } from 'node:child_process'
import {
    copyFileSync,
    cpSync,
    mkdirSync,
    mkdtempSync,
    readFileSync,
    readdirSync,
    rmSync,
    statSync,
    writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'
import { shellFiles } from '../../../scripts/app-preview/assets.ts'
import {
    previewNoticeFile,
    previewPackageFiles,
    renderPreviewNotices,
} from './preview-notices.ts'

const platformSource = 'https://github.com/RentnerProxy/platform.git'
const platformRevision = 'f9eee1b66519501b051ff182e891c5787905ac6b'
const shellSource = fileURLToPath(
    new URL('../../../scripts/app-preview/shell/', import.meta.url),
)
const viteConfig = fileURLToPath(
    new URL('./platform-preview.vite.mts', import.meta.url),
)
const sdkRoot = fileURLToPath(new URL('../../../', import.meta.url))

interface BuildOptions {
    readonly localPlatform?: string
    readonly browser?: string
}

function command(program: string, args: string[], cwd: string) {
    return execFileSync(program, args, {
        cwd,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'inherit'],
        windowsHide: true,
    }).trim()
}

function checkShell(directory: string) {
    const files = readdirSync(directory).toSorted()
    if (files.join(',') !== [...shellFiles, '.vite'].toSorted().join(','))
        throw new Error(
            'Expected only index.html, preview.js, preview.css and the Vite license report in the Platform preview build',
        )
    for (const file of shellFiles) {
        const info = statSync(join(directory, file))
        if (!info.isFile() || info.size === 0 || info.size > 8 * 1024 * 1024)
            throw new Error(`Invalid Platform preview build file: ${file}`)
    }
    const css = readFileSync(join(directory, 'preview.css'), 'utf8')
    const html = readFileSync(join(directory, 'index.html'), 'utf8')
    if (
        !html.includes('src="/preview.js"') ||
        !html.includes('href="/preview.css"') ||
        [...css.matchAll(/url\(\s*['"]?([^'"\s)]+)/gu)].some(
            (match) => !match[1]?.startsWith('data:'),
        )
    )
        throw new Error(
            'The Platform preview must use the packaged script, stylesheet and embedded CSS assets',
        )
}

function smokeBrowser(
    platform: string,
    shellDirectory: string,
    browser: string,
) {
    const fixture = join(platform, 'web/src/tests/fixtures/remote-ui-browser')
    const entry = join(fixture, 'sdk-preview-smoke.mts')
    copyFileSync(join(sdkRoot, 'tests/AppPreview/smoke-browser.mts'), entry)
    command(
        process.execPath,
        ['--no-env-file', 'ci', '--ignore-scripts'],
        fixture,
    )
    console.log(
        command(
            process.execPath,
            ['--no-env-file', entry, sdkRoot, shellDirectory, resolve(browser)],
            fixture,
        ),
    )
}

export function buildPreview(
    output: string,
    { localPlatform, browser }: BuildOptions = {},
) {
    const staging = mkdtempSync(join(tmpdir(), 'rentnerproxy-sdk-preview-'))
    const git = (args: string[]) => command('git', args, staging)
    const bun = (args: string[]) =>
        command(process.execPath, ['--no-env-file', ...args], staging)
    try {
        git(['init', '--quiet'])
        git([
            '-c',
            'advice.detachedHead=false',
            'fetch',
            '--depth=1',
            '--no-tags',
            '--no-recurse-submodules',
            localPlatform === undefined
                ? platformSource
                : resolve(localPlatform),
            platformRevision,
        ])
        git([
            '-c',
            'core.autocrlf=false',
            'checkout',
            '--quiet',
            '--detach',
            'FETCH_HEAD',
        ])
        if (git(['rev-parse', 'HEAD']) !== platformRevision)
            throw new Error(
                'Platform source does not match the reviewed preview revision',
            )

        console.log(`Building app preview from Platform ${platformRevision}`)
        bun(['ci', '--ignore-scripts', '--linker=isolated'])
        cpSync(shellSource, join(staging, 'web/src/appSdkPreview'), {
            recursive: true,
        })
        copyFileSync(viteConfig, join(staging, 'vite.sdk-preview.config.mts'))
        writeFileSync(
            join(staging, 'tsconfig.sdk-preview.json'),
            JSON.stringify({
                extends: './tsconfig.json',
                include: [
                    'web/src/appSdkPreview/**/*.ts',
                    'web/src/appSdkPreview/**/*.tsx',
                ],
            }),
        )
        bun(['--check', '--tsconfig-override', 'tsconfig.sdk-preview.json'])
        console.log(
            bun([
                'node_modules/vite/bin/vite.js',
                'build',
                '--config',
                'vite.sdk-preview.config.mts',
                '--configLoader',
                'native',
            ]),
        )

        const built = join(staging, 'sdk-preview-output')
        checkShell(built)
        const notices = renderPreviewNotices(staging, built, platformRevision)
        if (browser) smokeBrowser(staging, built, browser)
        const destination = resolve(output)
        mkdirSync(destination, { recursive: true })
        if (
            readdirSync(destination).some(
                (file) => !previewPackageFiles.some((name) => name === file),
            )
        )
            throw new Error(
                'The Platform preview output directory contains unrelated files',
            )
        for (const file of shellFiles)
            copyFileSync(join(built, file), join(destination, file))
        writeFileSync(join(destination, previewNoticeFile), notices)
    } finally {
        rmSync(staging, { recursive: true, force: true })
    }
}

if (import.meta.main) {
    const {
        values,
        positionals: [output, localPlatform, ...extra],
    } = parseArgs({
        allowPositionals: true,
        options: { browser: { type: 'string' } },
    })
    if (!output || extra.length)
        throw new Error(
            'Usage: preview:build <output directory> [local Platform Git repository] [--browser <Chromium executable>]',
        )
    buildPreview(output, { localPlatform, browser: values.browser })
}
