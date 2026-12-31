// bun install builds for the host. The Linux packaging script supplies a separate Windows output.
import { createHash } from 'node:crypto'
import { accessSync, constants, readFileSync } from 'node:fs'
import { chmod, copyFile, mkdir, mkdtemp, rename, rm, writeFile } from 'node:fs/promises'
import { dirname, join, resolve } from 'node:path'

import { packageManager } from '../package.json' with { type: 'json' }

if (packageManager !== `bun@${Bun.version}`) throw new Error(`Building the sidecar requires ${packageManager}`)

const root = import.meta.dir
const args = process.argv.slice(2)
const packaging = args[0] === '--windows'
if (packaging && !args[1]) throw new Error('Expected --windows <output.exe>')
const windows = packaging || process.platform === 'win32'
const name = windows ? 'lexmit-sidecar.exe' : 'lexmit-sidecar'
const output = packaging ? resolve(args[1]!) : join(root, 'bin', name)
const bin = dirname(output)
const archives = packaging ? args.slice(2) : args
const runtime = join(root, 'package', 'dist', 'runtime.mjs')
const git = join(bin, windows ? 'git/cmd/git.exe' : 'git')
const systemGit = windows ? null : Bun.which('git')
if (!windows && !systemGit) throw new Error('Git is required to build the sidecar')

async function run(cmd: string[], cwd: string): Promise<void> {
    const child = Bun.spawn(cmd, { cwd, stdin: 'ignore', stdout: 'inherit', stderr: 'inherit' })
    if ((await child.exited) !== 0) throw new Error(`${cmd[0]} failed`)
}

const cache = join(bin, '.build-hash')
const inputs = [import.meta.path, join(root, 'prepare.mts'), join(root, 'engines.json')]
if (systemGit) inputs.push(systemGit)
const gitFiles = [git]
if (windows) gitFiles.push(join(bin, 'git/ucrt64/bin/git.exe'), join(bin, 'git/ucrt64/bin/git-remote-https.exe'))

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

async function installGit(work: string): Promise<void> {
    if (systemGit) {
        const copy = join(work, 'git')
        await copyFile(systemGit, copy)
        await chmod(copy, 0o755)
        await rename(copy, git)
        return
    }

    // Windows Git needs its helpers and DLLs. Use the same verified MinGit for development and packaging.
    const url = 'https://github.com/git-for-windows/git/releases/download/v2.56.1.windows.2/MinGit-2.56.1.2-64-bit.zip'
    const sha256 = 'e9a9cad9be796c049d2bf709aadb728d85615011675b8e0c67548bda66f30d28'
    await run(['curl', '-fsSL', '-o', 'MinGit.zip', url], work)
    if (createHash('sha256').update(readFileSync(join(work, 'MinGit.zip'))).digest('hex') !== sha256) {
        throw new Error('MinGit archive failed its integrity check')
    }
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
        const flags = windows && process.platform !== 'win32'
            ? ['--target=bun-windows-x64']
            : ['--aot', '--trim', '--no-compile-function-source']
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
