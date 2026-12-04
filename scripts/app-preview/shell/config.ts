import { appManifest } from '@rentnerproxy/app-contracts/schemas'
import { z } from 'zod'
import { APP_UI_PREFIX } from '@/lib/AppUi/paths.ts'
import {
    appUiExtensions,
    resolveAppExtensions,
} from '@/lib/AppUi/extensions.ts'
import type { AppUiSummary } from '@/lib/AppUi/contract.ts'

const identifier = z.string().regex(/^[a-z0-9][a-z0-9_-]{0,63}$/u)
const entries = z.array(identifier).max(32).default([])
const declarations = z.object({
    routes: entries,
    dialogs: entries,
    events: entries,
})

const preview = z.object({
    manifest: appManifest,
    openapi: z.object({
        'x-rentnerproxy-ui': declarations.default({
            routes: [],
            dialogs: [],
            events: [],
        }),
        'x-rentnerproxy-extensions': z.unknown().optional(),
    }),
    uiBridgeVersion: z.string(),
    hosts: z
        .array(z.object({ id: z.uuid(), domains: z.array(z.string()).min(1) }))
        .max(100),
    frameBase: z
        .string()
        .refine(
            (path) =>
                path.startsWith(APP_UI_PREFIX) &&
                z.uuid().safeParse(path.slice(APP_UI_PREFIX.length, -1))
                    .success &&
                path.endsWith('/'),
        ),
})

export type PreviewHost = z.infer<typeof preview>['hosts'][number]

export async function readPreview() {
    const response = await fetch('/preview.json')
    if (!response.ok) throw new Error('Could not load preview configuration')
    const { manifest, openapi, uiBridgeVersion, hosts, frameBase } =
        preview.parse(await response.json())
    if (!manifest.ui) throw new Error('The preview requires an app UI')

    const { routes, dialogs, events } = openapi['x-rentnerproxy-ui']
    const permissionKeys = manifest.permissions.toSorted()
    const source = {
        name: manifest.display.name,
        slots: manifest.ui.slots,
        routes: [...new Set(['overview', ...routes])],
        permissionKeys,
        extensions: openapi['x-rentnerproxy-extensions'],
    }
    const app: AppUiSummary = {
        ...source,
        ...appUiExtensions(source, permissionKeys),
        appId: manifest.id,
        installationId: 'app-preview',
        generation: 1,
        uiBridgeVersion,
        dialogs,
        events,
    }
    return {
        app,
        hosts,
        framePath: frameBase + manifest.ui.entrypoint.slice('ui/'.length),
        columnOperations: new Map(
            resolveAppExtensions(source)?.hostColumns.map(
                ({ id, operation }) => [id, operation],
            ),
        ),
    }
}

export type PreviewConfig = Awaited<ReturnType<typeof readPreview>>
