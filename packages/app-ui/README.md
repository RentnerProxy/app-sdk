# @rentnerproxy/app-ui

The app side of RentnerProxy's UI bridge 1.3.0: an app keeps running in its sandboxed frame and the platform draws its
UI with the platform's own components. The package connects the frame to the platform, defines the 27 UI kit elements
with [Remote DOM](https://github.com/Shopify/remote-dom) and sends their changes as checked mutation records.

```bash
npm install @rentnerproxy/app-ui react react-dom
```

```ts
import { useState } from 'react'
import { Badge, Button, Card, mountAppUi, useAppCall, useAppContext } from '@rentnerproxy/app-ui/react'

function Status() {
    const call = useAppCall()
    const context = useAppContext()
    const [status, setStatus] = useState('unknown')
    return (
        <Card heading={context?.locale.startsWith('de') ? 'Zustand' : 'Status'}>
            <Badge tone={status === 'up' ? 'positive' : 'neutral'} label={status} />
            <Button
                label="Check now"
                onPress={async () => setStatus(String((await call('read-status')).status))}
            />
        </Card>
    )
}

mountAppUi(<Status />)
```

- **Components:** `Stack`, `Grid`, `Card`, `PageHeader`, `Nav`, `Text`, `Time`, `Measure`, `DescriptionList`,
  `DescriptionItem`, `Badge`, `Alert`, `State`, `Button`, `ActionMenu`, `Dialog`, `Tabs`, `TabPanel`, `Form`,
  `FormActions`, `TextField`, `NumberField`, `Toggle`, `Select`, `DataTable`, `TimeSeriesChart` and `StatusStrip`. Their
  props are the element's properties from the contract, `slot` and handlers such as `onPress` or `onChange` that
  receive the event detail.
- **Hooks:** `useAppContext` (theme, locale, route, the user's permission keys), `useAppCall` (app operations through the
  platform, rejecting with an `AppUiProblem`), `useNavigate`, `useConfirm` and `useToast`.
- **The platform holds the UI state:** tab selection, table sorting and filters and form drafts stay in the platform,
  and events tell the app what happened. Text is plain, so localize it with the context's `locale`.
- **Checked before it leaves the frame:** every record passes the contract and the rules the platform applies to its
  tree: allowed children and slots, each element's properties after every update, its events, the depth and the node
  count. A change the platform would reject, such as an unknown tone on a badge, throws an `AppUiRenderError` that names
  the element and property instead of retiring the frame.

Without React, `connectAppUi({ root })` from the main entry connects the bridge and renders the UI kit elements below
`root`; `defineUiKitElements()` defines the custom elements.

The app's manifest must require `uiBridge` `>=1.3.0 <2.0.0`. The package version is the contract version of the
[RentnerProxy app SDK](https://github.com/RentnerProxy/app-sdk).

Licensed under the MIT license.
