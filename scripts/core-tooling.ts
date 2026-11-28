const command = process.argv[2]
const channel = /^channel = "(\d+\.\d+\.\d+)"$/m.exec(
    await Bun.file('rust-toolchain.toml').text(),
)?.[1]
if (!channel) throw new Error('Cannot read the Rust channel.')
const manifest = ['--manifest-path', 'core/Cargo.toml']
const workspace = ['--locked', '--workspace', '--all-targets', '--all-features']
export const commands: Record<string, string[]> = {
    'tooling-build': [
        'build',
        ...manifest,
        '--locked',
        '--release',
        '-p',
        'app-sdk-tooling',
    ],
    check: ['check', ...manifest, ...workspace],
    test: ['test', ...manifest, ...workspace],
    lint: ['clippy', ...manifest, ...workspace, '--', '-D', 'warnings'],
    format: ['fmt', ...manifest, '--all'],
    'format:check': ['fmt', ...manifest, '--all', '--', '--check'],
}
const args = commands[command ?? '']
if (!args) throw new Error('Unknown Rust project command.')
// An explicit RUSTUP_TOOLCHAIN (for example in a container) wins over the pinned channel.
const cargo = process.env.RUSTUP_TOOLCHAIN
    ? ['cargo']
    : ['cargo', `+${channel}`]

const child = Bun.spawn([...cargo, ...args], {
    stdin: 'inherit',
    stdout: 'inherit',
    stderr: 'inherit',
    windowsHide: true,
})
const terminate = () => child.kill('SIGTERM')
const interrupt = () => child.kill('SIGINT')
process.once('SIGTERM', terminate)
process.once('SIGINT', interrupt)
process.exitCode = await child.exited
