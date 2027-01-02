// bun install builds for the host. The packaging scripts supply a target and a separate output.
import { createHash } from 'node:crypto'
import { accessSync, constants, readFileSync } from 'node:fs'
import { chmod, copyFile, mkdir, mkdtemp, rename, rm, symlink, writeFile } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'

import { packageManager } from '../package.json' with { type: 'json' }

if (packageManager !== `bun@${Bun.version}`) throw new Error(`Building the sidecar requires ${packageManager}`)

const root = import.meta.dir
const args = process.argv.slice(2)
const targets: Record<string, { platform: NodeJS.Platform, arch: string }> = {
    '--windows': { platform: 'win32', arch: 'x64' },
    '--macos-arm64': { platform: 'darwin', arch: 'arm64' },
    '--macos-x64': { platform: 'darwin', arch: 'x64' },
}
const packaging = args[0]?.startsWith('--') ?? false
const target = packaging ? targets[args[0]!] : { platform: process.platform, arch: process.arch }
if (!target || (packaging && !args[1])) throw new Error(`Expected ${Object.keys(targets).join(' | ')} <output>`)
const windows = target.platform === 'win32'
const macos = target.platform === 'darwin'
const native = target.platform === process.platform && target.arch === process.arch
const name = windows ? 'lexmit-sidecar.exe' : 'lexmit-sidecar'
const output = packaging ? resolve(args[1]!) : join(root, 'bin', name)
const bin = dirname(output)
const archives = packaging ? args.slice(2) : args
const runtime = join(root, 'package', 'dist', 'runtime.mjs')
const git = join(bin, windows ? 'git/cmd/git.exe' : macos ? 'git/bin/git' : 'git')
// macOS refuses to run a copy of its own Git, so only Linux uses the system's.
const systemGit = windows || macos ? null : Bun.which('git')
if (!windows && !macos && !systemGit) throw new Error('Git is required to build the sidecar')

async function run(cmd: string[], cwd: string): Promise<void> {
    const child = Bun.spawn(cmd, { cwd, stdin: 'ignore', stdout: 'inherit', stderr: 'inherit' })
    if ((await child.exited) !== 0) throw new Error(`${cmd[0]} failed`)
}

const cache = join(bin, '.build-hash')
const inputs = [import.meta.path, join(root, 'prepare.mts'), join(root, 'engines.json')]
if (systemGit) inputs.push(systemGit)
const gitFiles = [git]
if (windows) gitFiles.push(join(bin, 'git/ucrt64/bin/git.exe'), join(bin, 'git/ucrt64/bin/git-remote-https.exe'))
if (macos) gitFiles.push(join(bin, 'git/libexec/git-core/git-remote-https'), join(bin, 'git/libexec/git-core/git-upload-pack'))

function fingerprint(): string {
    const hash = createHash('sha256').update(JSON.stringify([Bun.version, process.platform, process.arch]))
    for (const file of [...inputs, output, runtime, ...gitFiles]) {
        hash.update(createHash('sha256').update(readFileSync(file)).digest())
    }
    return hash.digest('hex')
}

function current(): boolean {
    // Explicit archives must always pass through the integrity checks in prepare.mts.
    if (packaging || archives.length) return false
    try {
        accessSync(output, constants.X_OK)
        accessSync(git, constants.X_OK)
        return readFileSync(cache, 'utf8') === fingerprint()
    } catch {
        return false
    }
}

async function download(work: string, name: string, url: string, sha256: string): Promise<void> {
    await run(['curl', '-fsSL', '-o', name, url], work)
    if (createHash('sha256').update(readFileSync(join(work, name))).digest('hex') !== sha256) {
        throw new Error(`${name} failed its integrity check`)
    }
}

// The Git that GitHub Desktop ships. The app needs Git itself and its HTTPS helper, not the
// credential manager, LFS and scripts that make up most of the archive.
async function installMacGit(work: string): Promise<void> {
    const arch = target!.arch
    const sha256 = arch === 'arm64'
        ? '50d3cc0c2370304a137f52083912607b458fd05b2e1fed323379a8d264b5582a'
        : '4522e2bdcc52c8f205f5fe561d337a24fa0a16d190ac47eb85fcc09a5fdb9da4'
    await download(work, 'git.tar.gz', 'https://github.com/desktop/dugite-native/releases/download/v2.56.1-1/'
        + `dugite-native-v2.56.1-43cd244-macOS-${arch}.tar.gz`, sha256)
    const folder = join(work, 'git')
    const helpers = 'libexec/git-core'
    await mkdir(folder)
    await run(['tar', '-xzf', 'git.tar.gz', '-C', folder, './bin/git', `./${helpers}/git-remote-http`], work)
    await symlink('git-remote-http', join(folder, helpers, 'git-remote-https'))
    // Cloning from a local folder starts this one by name.
    await symlink('../../bin/git', join(folder, helpers, 'git-upload-pack'))
    // Only the checkout's own copy is replaced. Beside a package's output, a git folder is an error.
    if (!packaging) await rm(join(bin, 'git'), { recursive: true, force: true })
    await rename(folder, join(bin, 'git'))
}

async function installGit(work: string): Promise<void> {
    if (systemGit) {
        const copy = join(work, 'git')
        await copyFile(systemGit, copy)
        await chmod(copy, 0o755)
        await rename(copy, git)
        return
    }
    if (macos) return installMacGit(work)

    // Windows Git needs its helpers and DLLs. Use the same verified MinGit for development and packaging.
    const url = 'https://github.com/git-for-windows/git/releases/download/v2.56.1.windows.2/MinGit-2.56.1.2-64-bit.zip'
    const sha256 = 'e9a9cad9be796c049d2bf709aadb728d85615011675b8e0c67548bda66f30d28'
    await download(work, 'MinGit.zip', url, sha256)
    // Windows ships bsdtar as tar.exe. Git Bash can put GNU tar (no ZIP support) first on PATH.
    const tar = process.platform === 'win32' ? join(process.env['SystemRoot']!, 'System32', 'tar.exe') : 'bsdtar'
    const folder = join(bin, 'git')
    await mkdir(folder, { recursive: true })
    await run([tar, '-xf', 'MinGit.zip', '-C', folder], work)
    // Windows executables extracted on Linux do not need the Unix execute bit.
    for (const path of gitFiles) accessSync(path)
}

if (!current()) {
    const work = await mkdtemp(join(root, '.build-'))
    try {
        await run([process.execPath, join(root, 'prepare.mts'), work, ...archives], process.cwd())
        // Bun's AOT and trimming are native-only.
        const flags = native
            ? ['--aot', '--trim', '--no-compile-function-source']
            : [`--target=bun-${windows ? 'windows' : target.platform}-${target.arch}`]
        await run([process.execPath, 'build', '--compile', '--no-compile-autoload-dotenv',
            '--no-compile-autoload-bunfig', ...flags, 'main.mjs', '--outfile', name], work)
        await mkdir(bin, { recursive: true })
        await mkdir(dirname(runtime), { recursive: true })
        await installGit(work)
        await rename(join(work, name), output)
        await rename(join(work, 'runtime.mjs'), runtime)
        if (!packaging) await writeFile(cache, fingerprint())
    } finally {
        await rm(work, { recursive: true, force: true })
    }
}
