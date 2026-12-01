// The native bridge rejects structured-clone values that are outside these wire limits.
export const maxCallPayloadBytes = 1_048_576
export const maxCallPayloadDepth = 64
export const maxRemoteBatchBytes = 4 * 1_048_576

const utf8 = new TextEncoder()
const loneSurrogate = /\p{Cs}/u

/** The serialized size of bounded wire JSON, or undefined for values the host would reject. */
export function wireJsonBytes(
    value: unknown,
    maxBytes: number,
    maxDepth: number,
) {
    let budget = maxBytes
    const visited = new Set<object>()

    function inspect(member: unknown, depth: number): boolean {
        if (--budget < 0) return false
        if (member === null || typeof member === 'boolean') return true
        if (typeof member === 'number')
            return Math.abs(member) <= Number.MAX_SAFE_INTEGER
        if (typeof member === 'string') {
            budget -= member.length
            return budget >= 0 && !loneSurrogate.test(member)
        }
        if (
            typeof member !== 'object' ||
            depth >= maxDepth ||
            visited.has(member)
        )
            return false

        visited.add(member)
        if (Array.isArray(member)) {
            for (const item of member as readonly unknown[])
                if (!inspect(item, depth + 1)) return false
        } else {
            if (Object.getPrototypeOf(member) !== Object.prototype) return false
            for (const key of Object.keys(member)) {
                const item: unknown = Reflect.get(member, key)
                if (!inspect(key, depth + 1) || !inspect(item, depth + 1))
                    return false
            }
        }
        visited.delete(member)
        return true
    }

    if (!inspect(value, 0)) return undefined
    const bytes = utf8.encode(JSON.stringify(value)).length
    return bytes <= maxBytes ? bytes : undefined
}
