import { createRemoteElement } from '@remote-dom/core/elements'
import {
    uiKitCatalog,
    uiKitElements,
    type UiKitElement,
} from '@rentnerproxy/app-contracts'

/**
 * The Remote DOM element of one UI kit element: every catalog property is a remote property and
 * every catalog event a remote event. Properties never reflect to attributes, and none is read
 * as an event callback, not even `open`, whose name starts like one.
 */
function uiKitElementClass(element: UiKitElement) {
    const { properties, events } = uiKitCatalog[element]
    return createRemoteElement({
        properties: Object.fromEntries(
            Object.keys(properties.shape).map((name) => [
                name,
                { attribute: false, event: false },
            ]),
        ),
        events: [...events],
    })
}

/**
 * Define the custom elements of UI kit v1, such as `ui-button`, in this document. Call it before
 * rendering them; elements already defined, for example by a second copy, are left alone.
 */
export function defineUiKitElements(
    registry: CustomElementRegistry = customElements,
) {
    for (const element of uiKitElements)
        if (!registry.get(element))
            registry.define(element, uiKitElementClass(element))
}
