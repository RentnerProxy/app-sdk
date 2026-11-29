import { uiKitCatalog, type UiKitElement } from '@rentnerproxy/app-contracts'
import {
    createContext,
    createElement,
    useContext,
    useLayoutEffect,
    useMemo,
    useRef,
    useSyncExternalStore,
    type ReactElement,
    type ReactNode,
} from 'react'
import { createRoot } from 'react-dom/client'

import {
    connectAppUi,
    type AppUiClient,
    type AppUiClientOptions,
} from './bridge.ts'
import type {
    AppUiContext,
    AppUiEventDetails,
    UiKitProperties,
} from './types.ts'

const ClientContext = createContext<AppUiClient | undefined>(undefined)

/** Makes a connected client available to the hooks of this package. */
export function AppUiProvider({
    client,
    children,
}: {
    readonly client: AppUiClient
    readonly children?: ReactNode
}) {
    return createElement(ClientContext.Provider, { value: client }, children)
}

export function useAppUiClient(): AppUiClient {
    const client = useContext(ClientContext)
    if (!client)
        throw new Error('App UI hooks need an AppUiProvider or mountAppUi.')
    return client
}

/** The platform's context for this frame: theme, locale, route and the user's keys. */
export function useAppContext(): AppUiContext | undefined {
    const client = useAppUiClient()
    return useSyncExternalStore(
        client.subscribe,
        client.context,
        client.context,
    )
}

/** Calls an operation of the app through the platform. */
export function useAppCall(): AppUiClient['call'] {
    return useAppUiClient().call
}

export function useNavigate(): AppUiClient['navigate'] {
    return useAppUiClient().navigate
}

export function useToast(): AppUiClient['toast'] {
    return useAppUiClient().toast
}

export function useConfirm(): AppUiClient['confirm'] {
    return useAppUiClient().confirm
}

/**
 * Render a React app that the platform draws with its own components: connects the bridge with
 * remote rendering, defines the UI kit elements and renders `app` into its root element.
 */
export function mountAppUi(
    app: ReactNode,
    options: Omit<AppUiClientOptions, 'root'> & {
        readonly container?: Element
    } = {},
) {
    const { container: given, ...clientOptions } = options
    const container =
        given ?? document.body.appendChild(document.createElement('div'))
    const client = connectAppUi({ ...clientOptions, root: container })
    const root = createRoot(container)
    root.render(createElement(AppUiProvider, { client }, app))
    return {
        client,
        unmount() {
            root.unmount()
            client.close()
        },
    }
}

type Handlers<Element extends UiKitElement> =
    Element extends keyof AppUiEventDetails
        ? {
              readonly [
                  Event in keyof AppUiEventDetails[Element] as `on${Capitalize<Event & string>}`
              ]?: (detail: AppUiEventDetails[Element][Event]) => void
          }
        : unknown

/** The props of a UI kit component: the element's properties, its events and a slot. */
export type UiKitComponentProps<Element extends UiKitElement> =
    UiKitProperties<Element> &
        Handlers<Element> & {
            /** Places the element in a named slot of its parent, such as a dialog's `footer`. */
            readonly slot?: string
            readonly children?: ReactNode
        }

/** A React component of one UI kit element; named so declarations keep the element's types. */
export type UiKitComponent<Element extends UiKitElement> = ((
    props: UiKitComponentProps<Element>,
) => ReactElement) & { displayName: string }

function handlerName(event: string) {
    return `on${event.charAt(0).toUpperCase()}${event.slice(1)}`
}

function detailOf(event: Event) {
    return event instanceof CustomEvent ? (event.detail as unknown) : undefined
}

/**
 * A React component for one UI kit element. Its listeners stay the same function across renders
 * and call the latest handler, so a new handler on each render sends nothing to the platform.
 */
function uiKitComponent<Element extends UiKitElement>(
    element: Element,
    displayName: string,
): UiKitComponent<Element> {
    const events = uiKitCatalog[element].events
    function UiKitComponent(props: UiKitComponentProps<Element>): ReactElement {
        const latest = useRef<Record<string, unknown>>(props)
        useLayoutEffect(() => {
            latest.current = props
        })
        const listeners = useMemo(
            () =>
                new Map(
                    events.map((event) => [
                        event,
                        (remoteEvent: Event) => {
                            const handler = latest.current[handlerName(event)]
                            if (typeof handler === 'function')
                                handler(detailOf(remoteEvent))
                        },
                    ]),
                ),
            [],
        )
        const handlers = new Set(events.map(handlerName))
        const attributes: Record<string, unknown> = {}
        for (const [name, value] of Object.entries(props))
            if (name !== 'children' && !handlers.has(name))
                attributes[name] = value
        for (const event of events)
            if (
                typeof (props as Record<string, unknown>)[
                    handlerName(event)
                ] === 'function'
            )
                attributes[`on${event}`] = listeners.get(event)
        return createElement(element, attributes, props.children)
    }
    UiKitComponent.displayName = displayName
    return UiKitComponent
}

export const Stack: UiKitComponent<'ui-stack'> = uiKitComponent(
    'ui-stack',
    'Stack',
)
export const Grid: UiKitComponent<'ui-grid'> = uiKitComponent('ui-grid', 'Grid')
export const Card: UiKitComponent<'ui-card'> = uiKitComponent('ui-card', 'Card')
export const PageHeader: UiKitComponent<'ui-page-header'> = uiKitComponent(
    'ui-page-header',
    'PageHeader',
)
export const Nav: UiKitComponent<'ui-nav'> = uiKitComponent('ui-nav', 'Nav')
export const Text: UiKitComponent<'ui-text'> = uiKitComponent('ui-text', 'Text')
export const Time: UiKitComponent<'ui-time'> = uiKitComponent('ui-time', 'Time')
export const Measure: UiKitComponent<'ui-measure'> = uiKitComponent(
    'ui-measure',
    'Measure',
)
export const DescriptionList: UiKitComponent<'ui-description-list'> =
    uiKitComponent('ui-description-list', 'DescriptionList')
export const DescriptionItem: UiKitComponent<'ui-description-item'> =
    uiKitComponent('ui-description-item', 'DescriptionItem')
export const Badge: UiKitComponent<'ui-badge'> = uiKitComponent(
    'ui-badge',
    'Badge',
)
export const Alert: UiKitComponent<'ui-alert'> = uiKitComponent(
    'ui-alert',
    'Alert',
)
export const State: UiKitComponent<'ui-state'> = uiKitComponent(
    'ui-state',
    'State',
)
export const Button: UiKitComponent<'ui-button'> = uiKitComponent(
    'ui-button',
    'Button',
)
export const ActionMenu: UiKitComponent<'ui-action-menu'> = uiKitComponent(
    'ui-action-menu',
    'ActionMenu',
)
export const Dialog: UiKitComponent<'ui-dialog'> = uiKitComponent(
    'ui-dialog',
    'Dialog',
)
export const Tabs: UiKitComponent<'ui-tabs'> = uiKitComponent('ui-tabs', 'Tabs')
export const TabPanel: UiKitComponent<'ui-tab-panel'> = uiKitComponent(
    'ui-tab-panel',
    'TabPanel',
)
export const Form: UiKitComponent<'ui-form'> = uiKitComponent('ui-form', 'Form')
export const FormActions: UiKitComponent<'ui-form-actions'> = uiKitComponent(
    'ui-form-actions',
    'FormActions',
)
export const TextField: UiKitComponent<'ui-text-field'> = uiKitComponent(
    'ui-text-field',
    'TextField',
)
export const NumberField: UiKitComponent<'ui-number-field'> = uiKitComponent(
    'ui-number-field',
    'NumberField',
)
export const Toggle: UiKitComponent<'ui-toggle'> = uiKitComponent(
    'ui-toggle',
    'Toggle',
)
export const Select: UiKitComponent<'ui-select'> = uiKitComponent(
    'ui-select',
    'Select',
)
export const DataTable: UiKitComponent<'ui-data-table'> = uiKitComponent(
    'ui-data-table',
    'DataTable',
)
export const TimeSeriesChart: UiKitComponent<'ui-time-series-chart'> =
    uiKitComponent('ui-time-series-chart', 'TimeSeriesChart')
export const StatusStrip: UiKitComponent<'ui-status-strip'> = uiKitComponent(
    'ui-status-strip',
    'StatusStrip',
)
