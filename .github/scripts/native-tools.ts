import { runNativeTool, runNativeToolSync } from '../../scripts/native-tool.ts'

// Each Rust operation defines its own response type.
/* oxlint-disable typescript/no-unnecessary-type-parameters */

export function runTooling<T>(operation: string, input: unknown): Promise<T> {
    return runNativeTool<T>('app-sdk-tooling', operation, input)
}

export function runToolingSync<T>(operation: string, input: unknown): T {
    return runNativeToolSync<T>('app-sdk-tooling', operation, input)
}
