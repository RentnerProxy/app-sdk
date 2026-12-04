import { lstat, realpath } from 'node:fs/promises'
import { extname, isAbsolute, relative, resolve, sep } from 'node:path'

export const shellFiles = ['index.html', 'preview.js', 'preview.css'] as const
const assetLimit = 8 * 1024 * 1024

const type = (contentType: string, destination: string) => ({
    contentType,
    destination,
})
const script = type('text/javascript; charset=utf-8', 'script')
const assetTypes = new Map([
    ['.js', script],
    ['.mjs', script],
    ['.css', type('text/css; charset=utf-8', 'style')],
    ['.svg', type('image/svg+xml', 'image')],
    ['.png', type('image/png', 'image')],
    ['.jpg', type('image/jpeg', 'image')],
    ['.jpeg', type('image/jpeg', 'image')],
    ['.webp', type('image/webp', 'image')],
    ['.avif', type('image/avif', 'image')],
    ['.gif', type('image/gif', 'image')],
    ['.ico', type('image/x-icon', 'image')],
    ['.woff', type('font/woff', 'font')],
    ['.woff2', type('font/woff2', 'font')],
    ['.ttf', type('font/ttf', 'font')],
    ['.otf', type('font/otf', 'font')],
])

export const privateHeaders = {
    'Cache-Control': 'private, no-store',
    'X-Content-Type-Options': 'nosniff',
    'Referrer-Policy': 'no-referrer',
}

export async function previewAsset(
    directory: string,
    path: string,
    allowHardLinks = false,
) {
    if (
        path.length > 240 ||
        !path.split('/').every((part) => /^[\w-]+(?:\.[\w-]+)*$/u.test(part))
    )
        return undefined
    const filename = resolve(directory, path)
    try {
        const file = await realpath(filename)
        const relation = relative(directory, file)
        if (
            isAbsolute(relation) ||
            relation === '..' ||
            relation.startsWith(`..${sep}`)
        )
            return undefined
        const metadata = await lstat(filename)
        if (
            metadata.isFile() &&
            (allowHardLinks || metadata.nlink === 1) &&
            metadata.size <= assetLimit
        )
            return Bun.file(file)
    } catch {
        return undefined
    }
    return undefined
}

export async function appAssetResponse(
    request: Request,
    directory: string,
    path: string,
    entrypoint: string,
    origin: string,
    frameBase: string,
) {
    const document = path === entrypoint
    const destination = request.headers.get('sec-fetch-dest')
    const mode = request.headers.get('sec-fetch-mode')
    const requestOrigin = request.headers.get('origin')
    const assetType = assetTypes.get(extname(path).toLowerCase())
    if (
        document
            ? destination !== 'iframe' ||
              mode !== 'navigate' ||
              request.headers.get('sec-fetch-site') !== 'same-origin'
            : (requestOrigin !== null && requestOrigin !== 'null') ||
              (mode !== 'cors' && mode !== 'no-cors') ||
              !assetType ||
              assetType.destination !== destination
    )
        return new Response(null, { status: 403 })

    const file = await previewAsset(directory, path)
    if (!file) return new Response(null, { status: 404 })
    const source = origin + frameBase
    return new Response(file, {
        headers: {
            ...privateHeaders,
            'Content-Type': document
                ? 'text/html; charset=utf-8'
                : (assetType?.contentType ?? 'application/octet-stream'),
            'Content-Security-Policy': [
                "default-src 'none'",
                "base-uri 'none'",
                "form-action 'none'",
                `frame-ancestors ${origin}`,
                `script-src ${source}`,
                `style-src ${source}`,
                `img-src ${source}`,
                `font-src ${source}`,
                'sandbox allow-scripts',
            ].join('; '),
            ...(document
                ? {
                      'Cross-Origin-Opener-Policy': 'same-origin',
                      'Cross-Origin-Resource-Policy': 'same-origin',
                  }
                : {
                      'Cross-Origin-Resource-Policy': 'cross-origin',
                      'Access-Control-Allow-Origin': 'null',
                  }),
        },
    })
}
