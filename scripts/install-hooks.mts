import { execFileSync, spawnSync, type ExecFileSyncOptionsWithStringEncoding } from 'node:child_process'
import { accessSync, constants, existsSync, lstatSync, readFileSync, readdirSync, type Dirent } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('..', import.meta.url))
const hooksPath = '.githooks'
const gitOptions: ExecFileSyncOptionsWithStringEncoding = { cwd: root, encoding: 'utf8' }

function isExecutable(path: string): boolean {
    try {
        accessSync(path, constants.X_OK)
        return true
    } catch {
        return false
    }
}

function installHooks(): void {
    if (process.env['CI'] || !existsSync(join(root, '.git'))) return

    const configured = spawnSync('git', ['config', '--get', 'core.hooksPath'], gitOptions)
    if (configured.error) throw configured.error
    if (configured.status === 0) {
        if (configured.stdout.trim() !== hooksPath) {
            console.warn('lexmit-app skipped hook setup because core.hooksPath is already configured.')
        }
        return
    }
    if (configured.status !== 1) throw new Error(configured.stderr || 'Could not read Git config')

    // Respect hooks someone installed by hand instead of silently turning them off.
    const defaultHooks = execFileSync(
        'git',
        ['rev-parse', '--path-format=absolute', '--git-path', 'hooks'],
        gitOptions
    ).trim()
    // A byte-for-byte copy of a hook the repository tracks, as an executable, is not custom.
    // Untracked files in .githooks don't count, so a hook of your own is never turned off.
    const trackedHooks = new Set(
        execFileSync('git', ['ls-files', '--cached', '--stage', '-z', '--', hooksPath], gitOptions)
            .split('\0')
            .flatMap(line => /^100755 [0-9a-f]+ 0\t(.+)$/.exec(line)?.[1] ?? [])
    )
    // The checked-out replacement must be the same file, and one this user may run, since Git
    // skips a hook it can't execute.
    const isTrackedCopy = (entry: Dirent): boolean => {
        const tracked = `${hooksPath}/${entry.name}`
        if (!entry.isFile() || !trackedHooks.has(tracked)) return false
        const replacement = join(root, tracked)
        if (!lstatSync(replacement, { throwIfNoEntry: false })?.isFile() || !isExecutable(replacement)) return false
        const copy = readFileSync(join(defaultHooks, entry.name))
        const staged = execFileSync('git', ['cat-file', 'blob', `:${tracked}`], { cwd: root })
        return copy.equals(staged) && copy.equals(readFileSync(replacement))
    }
    if (existsSync(defaultHooks)) {
        const existing = readdirSync(defaultHooks, { withFileTypes: true }).filter(
            entry => !entry.isDirectory() && !entry.name.endsWith('.sample')
        )
        const customHook = existing.find(entry => !isTrackedCopy(entry))
        if (customHook) {
            console.warn(`lexmit-app skipped hook setup because ${customHook.name} already exists.`)
            return
        }
        // Worktrees share core.hooksPath but each reads .githooks from its own checkout, where
        // a replacement may be missing. Only this one was checked, so leave the others' hooks be.
        // Listed only when there are hooks to keep, since -z needs Git 2.36.
        if (existing.length > 0) {
            const worktrees = execFileSync('git', ['worktree', 'list', '--porcelain', '-z'], gitOptions)
                .split('\0')
                .filter(line => line.startsWith('worktree '))
            if (worktrees.length > 1) {
                console.warn('lexmit-app skipped hook setup because this repository has other worktrees with hooks.')
                return
            }
        }
    }

    execFileSync('git', ['config', '--local', 'core.hooksPath', hooksPath], gitOptions)
}

// Hook setup is a convenience. It must never fail bun install.
try {
    installHooks()
} catch (error) {
    console.warn(`lexmit-app skipped hook setup: ${error instanceof Error ? error.message : String(error)}`)
}
