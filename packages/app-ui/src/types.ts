import type {
    UiKitElement,
    uiKitCatalog,
    uiKitEvents,
} from '@rentnerproxy/app-contracts'

/** What the platform tells the app about the user's view. */
export interface AppUiContext {
    readonly theme: 'light' | 'dark'
    /** A BCP 47 tag such as `de-DE`; the app localizes all UI kit text with it. */
    readonly locale: string
    readonly route: string
    readonly ready: boolean
    /** The app's permission keys the user holds, from UI bridge 1.2.0; undefined on older hosts. */
    readonly permissionKeys: readonly string[] | undefined
}

export interface AppUiToast {
    readonly tone: 'success' | 'error' | 'info' | 'warning'
    readonly heading?: string
    readonly text: string
}

export type AppUiEvent = (typeof uiKitEvents)[number]

/** The properties an app sets on one UI kit element, as the catalog checks them. */
export type UiKitProperties<Element extends UiKitElement> = ReturnType<
    (typeof uiKitCatalog)[Element]['properties']['parse']
>

export type AppUiFormValue = string | number | boolean | null

/** What the platform sends with each event, by element and event. */
export interface AppUiEventDetails {
    readonly 'ui-nav': { readonly navigate: { readonly route: string } }
    readonly 'ui-button': { readonly press: Record<string, never> }
    readonly 'ui-action-menu': { readonly select: { readonly id: string } }
    readonly 'ui-dialog': { readonly close: Record<string, never> }
    readonly 'ui-tabs': { readonly change: { readonly value: string } }
    readonly 'ui-form': {
        readonly submit: {
            readonly values: Readonly<Record<string, AppUiFormValue>>
            readonly version: string
        }
        readonly change: {
            readonly values: Readonly<Record<string, AppUiFormValue>>
            readonly dirty: boolean
            readonly valid: boolean
        }
    }
    readonly 'ui-form-actions': { readonly close: Record<string, never> }
    readonly 'ui-text-field': {
        readonly change: { readonly value: string }
        readonly blur: { readonly value: string }
    }
    readonly 'ui-number-field': {
        readonly change: { readonly value: number | null }
        readonly blur: { readonly value: number | null }
    }
    readonly 'ui-toggle': { readonly change: { readonly value: boolean } }
    readonly 'ui-select': { readonly change: { readonly value: string | null } }
    readonly 'ui-data-table': {
        readonly query: AppUiTableQuery
        readonly action: { readonly action: string; readonly row: string }
    }
}

/** A remote table asks the app for the rows of this state. */
export interface AppUiTableQuery {
    readonly search: string
    /** Text and select filters carry a string; date range filters `{ from?, to? }` as `YYYY-MM-DD`. */
    readonly filters: readonly {
        readonly column: string
        readonly value: unknown
    }[]
    readonly sort: { readonly column: string; readonly desc: boolean } | null
    readonly page: { readonly index: number; readonly size: number }
}

/** A problem the platform or the app answered an operation with. */
export interface AppUiProblemDetails {
    readonly status: number
    readonly code: string
    readonly title: string
    readonly type: string
    readonly requestId?: string
    readonly detail?: string
}

export class AppUiProblem extends Error {
    readonly status: number
    readonly code: string
    readonly type: string
    readonly requestId: string | undefined
    readonly detail: string | undefined

    constructor(problem: AppUiProblemDetails) {
        super(problem.title)
        this.name = 'AppUiProblem'
        this.status = problem.status
        this.code = problem.code
        this.type = problem.type
        this.requestId = problem.requestId
        this.detail = problem.detail
    }
}
