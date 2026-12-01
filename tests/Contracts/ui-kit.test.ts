import { describe, expect, test } from 'bun:test'
import {
    parseUiKitProperties,
    uiKitAccepts,
    uiKitCatalog,
    uiKitElements,
    uiKitEvents,
} from '../../contracts/v1/index.ts'
import { parseProtocolDocument } from '../../contracts/v1/validation.ts'
import { buildContractDocuments } from '../../contracts/v1/schemas.ts'
import { uiKitPropertiesName } from '../../contracts/v1/ui-kit.ts'
import uiKitFixtures from '../../contracts/v1/ui-kit-fixtures.json'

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

describe('UI kit strictness', () => {
    test('rejects inherited slot names instead of throwing', () => {
        for (const slot of ['constructor', 'toString', '__proto__'])
            expect(uiKitAccepts('ui-dialog', 'ui-button', slot)).toBeFalse()
    })

    test('measures an event detail as sent, including members the parser drops', () => {
        const binding = {
            installId: 'reference-install',
            installationGeneration: 7,
            generation: 2,
        }
        const event = (detail: string) =>
            JSON.parse(
                JSON.stringify({
                    type: 'remote:event',
                    ...binding,
                    node: '3',
                    event: 'press',
                }).slice(0, -1) +
                    ',"detail":' +
                    detail +
                    '}',
            ) as unknown
        const oversized = '{"__proto__":"' + 'x'.repeat(65_536) + '"}'
        expect(() =>
            parseProtocolDocument('UiBridgeMessage', event(oversized)),
        ).toThrow()
        expect(() =>
            parseProtocolDocument(
                'UiBridgeMessage',
                event('{"value":"' + 'x'.repeat(100) + '"}'),
            ),
        ).not.toThrow()
    })
})

describe('shared UI kit fixtures', () => {
    test('give every element one accepted and one rejected node', () => {
        for (const element of uiKitElements) {
            const cases = uiKitFixtures.cases.filter(
                (fixture) => fixture.element === element,
            )
            expect(
                cases.filter(({ valid }) => valid),
                element,
            ).toHaveLength(1)
            expect(
                cases.filter(({ valid }) => !valid),
                element,
            ).toHaveLength(1)
        }
        expect(uiKitFixtures.cases).toHaveLength(uiKitElements.length * 2)
    })

    for (const fixture of [
        ...uiKitFixtures.cases,
        ...uiKitFixtures.selectLengthCases,
    ]) {
        test(fixture.title, () => {
            expect(fixture.schema).toBe('RemoteNode')
            expect(fixture.document.element).toBe(fixture.element)
            if (fixture.valid)
                expect(
                    parseProtocolDocument('RemoteNode', fixture.document),
                ).toEqual(fixture.document)
            else
                expect(() =>
                    parseProtocolDocument('RemoteNode', fixture.document),
                ).toThrow()
        })
    }

    for (const {
        title,
        character,
        count,
        valid,
    } of uiKitFixtures.textLengthCases) {
        test(title, () => {
            const record: [2, string, string] = [
                2,
                '1',
                character.repeat(count),
            ]
            if (valid)
                expect(
                    parseProtocolDocument('RemoteMutationRecord', record),
                ).toEqual(record)
            else
                expect(() =>
                    parseProtocolDocument('RemoteMutationRecord', record),
                ).toThrow()
        })
    }
})
