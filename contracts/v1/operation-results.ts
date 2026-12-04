const maxSchemaDepth = 20
const maxSchemaNodes = 192
const maxSchemaBytes = 32 * 1024
const maxSchemaPatterns = 8
const maxPatternBytes = 1024
const maxReferenceBytes = 1024
const maxEntries = 100
const utf8 = new TextEncoder()
const composedKeywords = ['allOf', 'anyOf', 'oneOf']
const schemaArrays = new Set([...composedKeywords, 'prefixItems'])
const literals = new Set([
    'type',
    'const',
    'minimum',
    'maximum',
    'exclusiveMinimum',
    'exclusiveMaximum',
    'multipleOf',
    'minLength',
    'maxLength',
    'minItems',
    'maxItems',
    'minProperties',
    'maxProperties',
])
const annotations = new Set([
    'title',
    'description',
    'default',
    'examples',
    'example',
    'deprecated',
])

type ObjectValue = Record<string, unknown>
type Schema = ObjectValue | boolean
type Budget = { bytes: number; nodes: number; patterns: number }

function isObject(value: unknown): value is ObjectValue {
    return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function object(value: unknown): ObjectValue | undefined {
    return isObject(value) ? value : undefined
}

export function objectMember(value: unknown, key: string): unknown {
    const record = object(value)
    return record && Object.hasOwn(record, key) ? record[key] : undefined
}

function pointer(document: unknown, path: string): unknown {
    let value = document
    for (const token of path.slice(1).split('/')) {
        const key = token.replaceAll('~1', '/').replaceAll('~0', '~')
        value =
            Array.isArray(value) && /^(?:0|[1-9][0-9]*)$/u.test(key)
                ? (value[Number(key)] as unknown)
                : objectMember(value, key)
    }
    return value
}

function localResponsePointer(reference: unknown) {
    if (typeof reference !== 'string' || !reference.startsWith('#'))
        return undefined
    const fragment = reference.slice(1)
    if (
        fragment.includes('#') ||
        utf8.encode(fragment).length > maxReferenceBytes
    )
        return undefined
    try {
        const path = decodeURIComponent(fragment)
        if (path.startsWith('/') && !/~(?![01])/u.test(path)) return path
    } catch {
        return undefined
    }
    return undefined
}

function responseSchema(document: unknown, response: unknown): unknown {
    for (let depth = 0; depth <= maxSchemaDepth; depth++) {
        const member = object(response)
        if (!member) return undefined
        if (!Object.hasOwn(member, '$ref')) {
            return objectMember(
                objectMember(
                    objectMember(member, 'content'),
                    'application/json',
                ),
                'schema',
            )
        }
        const path = localResponsePointer(member.$ref)
        if (path === undefined) return undefined
        response = pointer(document, path)
    }
    return undefined
}

function charge(budget: Budget, bytes: number) {
    budget.bytes -= bytes
    return budget.bytes >= 0
}

function chargeLiteral(budget: Budget, value: unknown): boolean {
    const remaining = [value]
    while (remaining.length) {
        const item = remaining.pop()
        if (!charge(budget, 16)) return false
        if (typeof item === 'string') {
            if (!charge(budget, utf8.encode(item).length)) return false
        } else if (Array.isArray(item)) {
            for (const entry of item as readonly unknown[])
                remaining.push(entry)
        } else {
            for (const [key, entry] of Object.entries(object(item) ?? {})) {
                if (!charge(budget, utf8.encode(key).length)) return false
                remaining.push(entry)
            }
        }
    }
    return true
}

function expandSchema(
    document: unknown,
    value: unknown,
    budget: Budget,
    depth = 0,
): Schema | undefined {
    if (depth > maxSchemaDepth || --budget.nodes < 0 || !charge(budget, 16))
        return undefined
    if (typeof value === 'boolean') return value
    const schema = object(value)
    if (!schema) return undefined
    if (Object.hasOwn(schema, '$ref')) {
        if (Object.keys(schema).length !== 1 || typeof schema.$ref !== 'string')
            return undefined
        const name = /^#(\/components\/schemas\/[^/%]+)$/u.exec(
            schema.$ref,
        )?.[1]
        return name
            ? expandSchema(document, pointer(document, name), budget, depth + 1)
            : undefined
    }

    const fields: [string, unknown][] = []
    for (const [key, member] of Object.entries(schema)) {
        if (!charge(budget, utf8.encode(key).length)) return undefined
        if (annotations.has(key)) continue
        if (key === 'properties') {
            const properties = object(member)
            if (!properties) return undefined
            const children: [string, Schema][] = []
            for (const [name, child] of Object.entries(properties)) {
                if (!charge(budget, utf8.encode(name).length)) return undefined
                const expanded = expandSchema(
                    document,
                    child,
                    budget,
                    depth + 1,
                )
                if (expanded === undefined) return undefined
                children.push([name, expanded])
            }
            fields.push([key, Object.fromEntries(children)])
        } else if (key === 'items' || key === 'additionalProperties') {
            const expanded = expandSchema(document, member, budget, depth + 1)
            if (expanded === undefined) return undefined
            fields.push([key, expanded])
        } else if (schemaArrays.has(key)) {
            if (!Array.isArray(member)) return undefined
            const children: Schema[] = []
            for (const child of member as readonly unknown[]) {
                const expanded = expandSchema(
                    document,
                    child,
                    budget,
                    depth + 1,
                )
                if (expanded === undefined) return undefined
                children.push(expanded)
            }
            fields.push([key, children])
        } else {
            const supported =
                literals.has(key) ||
                ((key === 'enum' || key === 'required') &&
                    Array.isArray(member) &&
                    member.length <= maxEntries) ||
                (key === 'pattern' &&
                    typeof member === 'string' &&
                    utf8.encode(member).length <= maxPatternBytes &&
                    --budget.patterns >= 0)
            if (!supported || !chargeLiteral(budget, member)) return undefined
            fields.push([key, member])
        }
    }
    return Object.fromEntries(fields)
}

function hasType(
    schema: ObjectValue | undefined,
    type: string,
): schema is ObjectValue {
    return (
        schema?.type === type &&
        !composedKeywords.some((key) => Object.hasOwn(schema, key))
    )
}

function filterable(
    document: unknown,
    response: unknown,
    listField: string,
    idField: string,
) {
    const schema = object(
        expandSchema(document, responseSchema(document, response), {
            bytes: maxSchemaBytes,
            nodes: maxSchemaNodes,
            patterns: maxSchemaPatterns,
        }),
    )
    if (!hasType(schema, 'object') || schema.additionalProperties !== false)
        return false
    const properties = object(schema.properties)
    if (
        !properties ||
        Object.keys(properties).some(
            (key) => key !== listField && key !== 'nextCursor',
        )
    )
        return false
    if (Object.hasOwn(properties, 'nextCursor')) {
        const cursor = object(properties.nextCursor)
        if (
            !cursor ||
            composedKeywords.some((key) => Object.hasOwn(cursor, key))
        )
            return false
        const type = cursor.type
        if (
            type !== 'string' &&
            !(
                Array.isArray(type) &&
                type.length === 2 &&
                type.includes('string') &&
                type.includes('null')
            )
        )
            return false
    }
    const list = object(objectMember(properties, listField))
    if (!hasType(list, 'array') || Object.hasOwn(list, 'prefixItems'))
        return false
    const item = object(list.items)
    return (
        hasType(item, 'object') &&
        Array.isArray(item.required) &&
        item.required.includes(idField) &&
        objectMember(objectMember(item.properties, idField), 'type') ===
            'string'
    )
}

function fieldName(value: unknown): value is string {
    return (
        typeof value === 'string' && /^[A-Za-z][A-Za-z0-9_]{0,63}$/u.test(value)
    )
}

export function checkResultPolicies(
    document: unknown,
    supportsResults: boolean,
    reject: (message: string) => never,
) {
    for (const [path, methods] of Object.entries(
        object(objectMember(document, 'paths')) ?? {},
    )) {
        if (!/^\/app\/v1\/api\/[a-z0-9][a-z0-9_-]{0,63}$/u.test(path)) continue
        const operation = objectMember(methods, 'post')
        const access = objectMember(operation, 'x-rentnerproxy-access')
        const declaration = objectMember(access, 'results')
        if (declaration === undefined) continue
        const listField = objectMember(declaration, 'listField')
        const idField = objectMember(declaration, 'resourceIdField')
        if (!fieldName(listField) || !fieldName(idField))
            reject(path + ': Invalid x-rentnerproxy-access.results.')
        if (!supportsResults)
            reject(
                path +
                    ': Results require a platformApi minimum of 1.1.0 or newer.',
            )
        const response = objectMember(
            objectMember(operation, 'responses'),
            '200',
        )
        if (!filterable(document, response, listField, idField))
            reject(
                path +
                    ': Results require a filterable 200 application/json response schema.',
            )
    }
}
