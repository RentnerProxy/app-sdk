import { describe, expect, test } from 'bun:test'
import {
    parseUiKitProperties,
    uiKitAccepts,
    uiKitCatalog,
    uiKitElements,
    uiKitEvents,
} from '../../contracts/v1/index.ts'
import { buildContractDocuments } from '../../contracts/v1/schemas.ts'
import { uiKitPropertiesName } from '../../contracts/v1/ui-kit.ts'

describe('UI kit catalog', () => {
    test('names only known events, elements and slots', () => {
        for (const element of uiKitElements) {
            const entry = uiKitCatalog[element]
            expect(
                entry.events.every((event) => uiKitEvents.includes(event)),
            ).toBeTrue()
            const listed = [
                ...(Array.isArray(entry.children) ? entry.children : []),
                ...Object.values(entry.slots ?? {}).flat(),
            ]
            expect(
                listed.every((child) => uiKitElements.includes(child)),
            ).toBeTrue()
        }
    })

    test('exports every element schema as a named definition outside the protocol registry', () => {
        const schema = buildContractDocuments()['contracts.schema.json']
        for (const element of uiKitElements) {
            const name = uiKitPropertiesName(element)
            expect(schema.$defs).toHaveProperty(name)
            expect(schema['x-rentnerproxy-protocol-documents']).not.toContain(
                name,
            )
        }
        expect(uiKitPropertiesName('ui-time-series-chart')).toBe(
            'UiKitTimeSeriesChartProperties',
        )
    })

    test('checks properties per element', () => {
        expect(
            parseUiKitProperties('ui-badge', { tone: 'positive', label: 'Up' })
                .success,
        ).toBeTrue()
        expect(
            parseUiKitProperties('ui-badge', { tone: 'positive' }).success,
        ).toBeFalse()
        expect(
            parseUiKitProperties('ui-badge', {
                tone: 'positive',
                label: 'Up',
                style: 'x',
            }).success,
        ).toBeFalse()
        expect(
            parseUiKitProperties('ui-data-table', {
                columns: [{ id: 'actions', header: 'Actions', kind: 'text' }],
                rows: [],
            }).success,
        ).toBeFalse()
        expect(
            parseUiKitProperties('ui-form', {
                id: 'policy',
                values: { intervalSeconds: 60, enabled: true, domain: null },
                version: 'v1',
            }).success,
        ).toBeTrue()
    })
})

describe('uiKitAccepts', () => {
    test('allows elements at the root, never text or slots', () => {
        expect(uiKitAccepts(null, 'ui-stack')).toBeTrue()
        expect(uiKitAccepts(null, 'text')).toBeFalse()
        expect(uiKitAccepts(null, 'ui-button', 'footer')).toBeFalse()
    })

    test('follows the children and text rules of each element', () => {
        expect(uiKitAccepts('ui-stack', 'ui-data-table')).toBeTrue()
        expect(uiKitAccepts('ui-stack', 'text')).toBeTrue()
        expect(uiKitAccepts('ui-text', 'text')).toBeTrue()
        expect(uiKitAccepts('ui-text', 'ui-badge')).toBeFalse()
        expect(uiKitAccepts('ui-badge', 'text')).toBeFalse()
        expect(uiKitAccepts('ui-tabs', 'ui-tab-panel')).toBeTrue()
        expect(uiKitAccepts('ui-tabs', 'ui-button')).toBeFalse()
        expect(uiKitAccepts('ui-alert', 'text')).toBeTrue()
        expect(uiKitAccepts('ui-alert', 'ui-button')).toBeTrue()
        expect(uiKitAccepts('ui-alert', 'ui-form')).toBeFalse()
    })

    test('places children in declared slots only', () => {
        expect(uiKitAccepts('ui-dialog', 'ui-tabs', 'navigation')).toBeTrue()
        expect(
            uiKitAccepts('ui-dialog', 'ui-form-actions', 'footer'),
        ).toBeTrue()
        expect(uiKitAccepts('ui-dialog', 'ui-data-table', 'footer')).toBeFalse()
        expect(uiKitAccepts('ui-dialog', 'text', 'footer')).toBeFalse()
        expect(uiKitAccepts('ui-stack', 'ui-button', 'footer')).toBeFalse()
        expect(
            uiKitAccepts('ui-page-header', 'ui-action-menu', 'actions'),
        ).toBeTrue()
        expect(uiKitAccepts('ui-data-table', 'ui-select', 'toolbar')).toBeTrue()
    })
})
