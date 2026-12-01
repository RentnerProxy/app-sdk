import { z } from 'zod'
import { capabilityRequest, maxPermissions, permissionKey } from './manifest.ts'
import { appApiPayload, jsonValue } from './platform-api.ts'
import { positiveInteger, recordId } from './primitives.ts'
import {
    remoteMutationRecord,
    remoteNodeId,
    uiKitEvents,
    uiKitLimits,
} from './ui-kit.ts'
import { problem } from './wire.ts'

const binding = {
    installId: recordId,
    installationGeneration: positiveInteger.describe(
        'Installation generation assigned by the native manager.',
    ),
    generation: positiveInteger.describe(
        'Session channel generation. Each bootstrap increases it within the frame.',
    ),
}

const route = recordId.describe('Route ID from the host route allowlist.')

const ready = z
    .strictObject({
        type: z.literal('runtime:ready'),
        nonce: z
            .string()
            .min(1)
            .max(128)
            .regex(/^[A-Za-z0-9_-]+$/),
    })
    .describe(
        'The iframe targets the exact host origin and transfers one private document control port. The host checks the expected iframe WindowProxy, the opaque origin (the string "null"), and the nonce issued for this frame before accepting the port.',
    )

const bootstrap = z
    .strictObject({
        type: z.literal('runtime:bootstrap'),
        bridgeVersion: z.literal('1.0.0'),
        ...binding,
    })
    .describe(
        'The host selects the bridge version and transfers one fresh session port over the private document control port. Validate the port transfer separately from the payload.',
    )

const connected = z
    .strictObject({
        type: z.literal('connected'),
        ...binding,
        rendering: z
            .enum(['frame', 'remote'])
            .optional()
            .describe(
                'UI bridge 1.3.0 and newer: frame shows the iframe itself; remote keeps it hidden and has the host draw the UI kit tree the app sends with remote:mutate. Absent means frame. A host ignores the member for an app on an older bridge version.',
            ),
    })
    .describe(
        'The iframe acknowledges the bootstrap on the active session port.',
    )

const context = z
    .strictObject({
        type: z.literal('context'),
        ...binding,
        theme: z.enum(['light', 'dark']),
        locale: z
            .string()
            .max(64)
            .regex(/^[A-Za-z]{2,8}(?:-[A-Za-z0-9]{1,8})*$/),
        route,
        ready: z.boolean(),
        permissionKeys: z
            .array(permissionKey)
            .max(maxPermissions)
            .refine(
                (keys) =>
                    keys.every(
                        (key, index) => index === 0 || keys[index - 1] < key,
                    ),
                'Permission keys must be unique and in ascending order.',
            )
            .optional()
            .describe(
                'UI bridge 1.2.0 and newer: the keys from the manifest permissions that the current user holds, as the manifest declares them without the app ID qualifier. The entries are unique and in ascending ASCII order, which the SDK checks. A host sends the member only to an app whose negotiated uiBridge version is 1.2.0 or newer, and always includes it for such an app: an empty array means that the user holds none of the keys. A host never sends it to an app on an older bridge version, because the strict validators of those apps reject unknown members. The keys only help the UI choose what to show: the platform still enforces x-rentnerproxy-access on every call. bridgeVersion in runtime:bootstrap stays 1.0.0.',
            ),
    })
    .describe('The host sends current UI context on the active session port.')

const navigate = z
    .strictObject({ type: z.literal('navigate'), ...binding, route })
    .describe('The iframe requests a host route on the active session port.')

const dialog = z.strictObject({
    type: z.literal('dialog'),
    ...binding,
    requestId: recordId,
    dialogId: recordId.describe(
        'A dialog declared by the installed app. The host controls rendering and focus.',
    ),
})

const dialogResult = z.strictObject({
    type: z.literal('dialogResult'),
    ...binding,
    requestId: recordId,
    outcome: z.enum(['confirmed', 'cancelled']),
})

const apiRequest = z
    .strictObject({
        type: z.literal('apiRequest'),
        ...binding,
        requestId: recordId,
        operationId: recordId,
        idempotencyKey: recordId,
        payload: appApiPayload,
    })
    .describe(
        'Only call a declared operation through the authenticated app gateway with current permissions.',
    )

const apiResult = z.strictObject({
    type: z.literal('apiResult'),
    ...binding,
    requestId: recordId,
    result: z.discriminatedUnion('ok', [
        z.strictObject({ ok: z.literal(true), payload: appApiPayload }),
        z.strictObject({ ok: z.literal(false), problem }),
    ]),
})

const accessField = z
    .string()
    .regex(/^[A-Za-z][A-Za-z0-9_]{0,63}$/)
    .describe(
        'Name of a top-level member: at most 64 ASCII letters, digits and underscores, starting with a letter.',
    )
const accessCapability = capabilityRequest.describe(
    'A capability, with its scope, that the manifest requests. The platform checks it against the resources the installation is granted.',
)

/**
 * The `x-rentnerproxy-access` member of an operation in the app's OpenAPI document (the file the
 * manifest names as `api`). The platform reads it for every `post` operation at
 * `/app/v1/api/{operationId}`, where the path suffix equals `operationId`.
 */
export const operationAccess = z
    .strictObject({
        permissionKey: permissionKey.describe(
            'A key from the manifest permissions. The platform requires the user to hold it, qualified with the app ID, before it calls the operation. The platform ignores an operation whose key the manifest does not declare.',
        ),
        resource: z
            .strictObject({
                capability: accessCapability,
                resourceIdField: accessField.describe(
                    'Request member that holds the resource ID, as a string in the request body. The platform authorizes the user for that resource under the capability before it calls the operation.',
                ),
            })
            .optional()
            .describe(
                'Guard a request that names one resource. Null is invalid: omit the member instead.',
            ),
        results: z
            .strictObject({
                capability: accessCapability,
                listField: accessField.describe(
                    'Response member that holds the list.',
                ),
                resourceIdField: accessField.describe(
                    'Member of each list item that holds its resource ID as a string.',
                ),
            })
            .optional()
            .describe(
                'Platform API 1.1.0 and newer: filter a list response per user. The platform removes every item whose resource the user may not see under the capability before it answers the UI. The 200 response schema must be filterable: a closed object of type object with additionalProperties false whose only properties are listField and an optional nextCursor, without allOf, anyOf or oneOf; nextCursor is a string or a string or null type; listField is an array without composition whose items are objects without composition that list resourceIdField in required and declare it with type string. Otherwise the platform ignores the operation. Null is invalid: omit the member instead. A platform below 1.1.0 rejects the member and drops the operation, so require platformApi 1.1.0 or newer in the manifest.',
            ),
    })
    .describe(
        'Access rules of one UI operation of the app. permissionKey is required. resource and results are optional and independent. The platform enforces them on every call, whatever the UI sends.',
    )

const utf8 = new TextEncoder()

const remoteMutate = z
    .strictObject({
        type: z.literal('remote:mutate'),
        ...binding,
        records: z
            .array(remoteMutationRecord)
            .min(1)
            .max(uiKitLimits.recordsPerMessage),
    })
    .describe(
        'UI bridge 1.3.0 and newer, rendering remote: one ordered batch of Remote DOM mutations. The host applies a batch only as a whole, after it checked every element, property, slot and child against the UI kit catalog and the tree limits; a batch that fails retires the frame.',
    )

const remoteEvent = z
    .strictObject({
        type: z.literal('remote:event'),
        ...binding,
        node: remoteNodeId,
        event: z.enum(uiKitEvents),
        // Measure the input as sent: the record parser drops members such as __proto__.
        detail: z
            .unknown()
            .refine(
                (detail) =>
                    utf8.encode(JSON.stringify(detail) ?? '').byteLength <=
                    uiKitLimits.listenerDetailBytes,
            )
            .pipe(z.record(z.string(), jsonValue)),
    })
    .describe(
        'UI bridge 1.3.0 and newer: the host reports an event of a remote element whose listener the app declared. The SDK runtime calls the listener the app registered; detail is plain JSON of at most 64 KiB.',
    )

export const uiToast = z.strictObject({
    tone: z.enum(['success', 'error', 'info', 'warning']),
    heading: z
        .string()
        .regex(/^[^\p{Cc}\p{Cs}]{1,120}$/u, {
            error: 'Use 1 to 120 Unicode characters without controls.',
        })
        .optional(),
    text: z.string().regex(/^[^\p{Cc}\p{Cs}]{1,500}$/u, {
        error: 'Use 1 to 500 Unicode characters without controls.',
    }),
})

const toast = z
    .strictObject({
        type: z.literal('toast'),
        ...binding,
        ...uiToast.shape,
    })
    .describe(
        'UI bridge 1.3.0 and newer: the app asks the host for a toast. The host names the app in it and limits how many it shows.',
    )

export const uiBridgeSchemas = {
    OperationAccess: operationAccess,
    UiBridgeMessage: z
        .discriminatedUnion('type', [
            ready,
            bootstrap,
            connected,
            context,
            navigate,
            dialog,
            dialogResult,
            apiRequest,
            apiResult,
            remoteMutate,
            remoteEvent,
            toast,
        ])
        .describe(
            'Check the transfer count and ports outside payload validation. Require the active session port and matching install ID, installation generation, and channel generation for session messages. Close replaced session ports and revoke both ports when the document or installation binding expires. Protected resource actions require the current installation generation and authorization through the authenticated gateway.',
        ),
}
