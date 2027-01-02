// Selects the CI jobs a change needs, and checks their results in the CI passed job.
//
// Pull requests and pushes to main run the jobs their changed files need. Changes to CI itself,
// unclassified paths and diffs that cannot be verified run everything, as do scheduled and manual
// runs. Windows and macOS run whenever the Linux native job does, but they are experimental, so
// CI passed does not wait for them.
//
// Run it with `bun .github/scripts/ci-plan.mts`, or with `summary` in the CI passed job.

import { spawnSync } from 'node:child_process'
import { appendFileSync, readFileSync } from 'node:fs'

export const JOBS = ['changelog', 'translations', 'static', 'native', 'dependency-review'] as const
export type Job = (typeof JOBS)[number]

export interface Plan {
    jobs: Job[]
    windows: boolean
    macos: boolean
    base: string
    reason: string
}

const DOCS = new Set([
    'CONTRIBUTING.md',
    'LICENSE',
    'SECURITY.md',
    '.github/CODEOWNERS',
    '.github/pull_request_template.md',
    'scripts/windows/TESTING.txt',
    'scripts/macos/TESTING.txt',
])
const CHANGELOG_INPUTS = new Set(['CHANGELOG.md'])
// Lexmit writes and reads these, and scripts/consistency.mts checks that they exist and that
// the README has one status block.
const PRESENTATION_INPUTS = new Set([
    'README.md',
    'lexmit.config.json',
    'locales/README.md',
    'translation-contributors.generated.json',
])
const STATUS_ASSETS = 'assets/i18n/status/'
// check-support.mts is shared by both checks; static runs the consistency check.
const CHANGE_CHECKS = new Set(['scripts/changes.mts', 'scripts/changes.test.mts', 'scripts/check-support.mts'])
const VERSION_CHECKS = new Set(['scripts/consistency.mts', 'scripts/consistency.test.mts'])
const JS_DEPENDENCIES = new Set(['package.json', 'bun.lock'])
// Configures every Bun command, in every job.
const BUN_CONFIG = 'bunfig.toml'
const RUST_DEPENDENCIES = new Set(['Cargo.toml', 'Cargo.lock'])
const HOOK_INSTALLER = 'scripts/install-hooks.mts'
const RUST_INPUTS = new Set(['rust-toolchain.toml', 'scripts/catalogs.mts'])
const REPOSITORY_TOOLING = new Set([
    '.gitattributes',
    '.gitignore',
    'tsconfig.json',
    HOOK_INSTALLER,
    'scripts/checks.sh',
    'scripts/commit-message.mts',
    'scripts/commit-message.test.mts',
])

const startsWithAny = (path: string, prefixes: string[]): boolean => prefixes.some(prefix => path.startsWith(prefix))
const basename = (path: string): string => path.slice(path.lastIndexOf('/') + 1)

/** The plan for a list of changed paths, or for every job when the paths are unknown. */
export function planForPaths(paths: string[] | null, event: string, base = '', reason = ''): Plan {
    const checks = new Set<Job>()
    const add = (...jobs: Job[]): void => jobs.forEach(job => checks.add(job))
    const full = (why: string): Plan => ({
        jobs: JOBS.filter(job => event === 'pull_request' || job !== 'dependency-review'),
        windows: true,
        macos: true,
        base,
        reason: why,
    })

    if (paths === null) return full(reason)

    for (const path of paths) {
        if (path.endsWith('/package.json')) {
            // The app reads the Lexmit pin from every tracked package.json, so a nested one is
            // checked like the root one, even under docs/. Its folder's own jobs still run.
            add('static', 'dependency-review')
        }
        if (DOCS.has(path) || startsWithAny(path, ['docs/', '.github/ISSUE_TEMPLATE/'])) continue
        if (path.startsWith('.github/')) return full('GitHub configuration or CI code changed')
        if (path === BUN_CONFIG) return full('Bun configuration changed')
        if (CHANGELOG_INPUTS.has(path) || path.startsWith('.changes/')) {
            add('changelog')
        } else if (PRESENTATION_INPUTS.has(path) || path.startsWith(STATUS_ASSETS)) {
            add('translations', 'static')
        } else if (path.startsWith('locales/') && path.endsWith('.json')) {
            // The build embeds every locale in the interface catalog.
            add('translations', 'native')
        } else if (JS_DEPENDENCIES.has(path)) {
            // Native builds run bun install, including the sidecar postinstall script.
            add('translations', 'static', 'native', 'dependency-review')
        } else if (RUST_DEPENDENCIES.has(basename(path))) {
            // Includes each crate's manifest: adding an already locked dependency changes no lockfile.
            add('static', 'native', 'dependency-review')
        } else if (RUST_INPUTS.has(path) || startsWithAny(path, ['crates/', 'vendor/', '.cargo/'])) {
            add('static', 'native')
        } else if (path.startsWith('sidecar/')) {
            add('static', 'native')
        } else if (CHANGE_CHECKS.has(path)) {
            add('changelog', 'static')
        } else if (VERSION_CHECKS.has(path)) {
            add('static')
        } else if (
            path === 'scripts/package-windows.sh' ||
            path === 'scripts/package-macos.sh' ||
            startsWithAny(path, ['scripts/windows/', 'scripts/macos/'])
        ) {
            add('static')
        } else if (REPOSITORY_TOOLING.has(path) || path.startsWith('.githooks/')) {
            add('static')
        } else {
            return full('An unclassified path changed')
        }
    }

    if (event !== 'pull_request') checks.delete('dependency-review')
    return {
        jobs: JOBS.filter(job => checks.has(job)),
        windows: checks.has('native'),
        macos: checks.has('native'),
        base,
        reason: 'Changed files',
    }
}

const isObject = (value: unknown): value is Record<string, unknown> =>
    typeof value === 'object' && value !== null && !Array.isArray(value)

/** Reads a nested property of untrusted JSON, or undefined when any step is missing. */
function property(value: unknown, ...keys: string[]): unknown {
    let current = value
    for (const key of keys) {
        if (!isObject(current) || !Object.hasOwn(current, key)) return undefined
        current = current[key]
    }
    return current
}

/** Thrown when the checkout does not match the event, so the planner runs everything. */
class UnverifiedEvent extends Error {}

// Git prints paths as bytes. Strict decoding, so a name that is not UTF-8 can't be misread.
const UTF8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true })

interface Checkout {
    /** The repository the event checked out. */
    cwd: string
    /** The commit GitHub says the event is for. */
    sha: string | undefined
}

/**
 * Plans an event from its GitHub payload, checking that the checkout is the commit it names.
 * Anything that leaves the diff unverified runs everything: a payload without the expected
 * fields, a checkout of another commit, a failing Git command or a path that is not UTF-8.
 * Not finding Git at all is an error.
 */
export function planForEvent(
    event: string,
    payload: unknown,
    { cwd, sha }: Checkout = { cwd: process.cwd(), sha: process.env['GITHUB_SHA'] }
): Plan {
    if (event !== 'pull_request' && event !== 'push') return planForPaths(null, event, '', 'Scheduled or manual run')

    // Inherited Git variables, such as a hook's GIT_DIR, would point at another repository.
    const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')))
    const git = (...args: string[]): string => {
        const result = spawnSync('git', args, { cwd, env, stdio: ['ignore', 'pipe', 'ignore'], maxBuffer: Infinity })
        if (result.error) throw result.error
        if (result.status !== 0) throw new UnverifiedEvent(`git ${args[0]} failed`)
        try {
            return UTF8.decode(result.stdout)
        } catch {
            throw new UnverifiedEvent(`git ${args[0]} printed a path that is not UTF-8`)
        }
    }
    try {
        const checkout = git('rev-parse', 'HEAD').trim()
        if (sha === undefined || checkout !== sha) throw new UnverifiedEvent('Checkout does not match the event')
        let base: string
        if (event === 'pull_request') {
            const parents = git('show', '-s', '--format=%P', checkout).split(/\s+/).filter(Boolean)
            if (parents.length !== 2 || parents[1] !== property(payload, 'pull_request', 'head', 'sha')) {
                throw new UnverifiedEvent('PR checkout is not the expected merge commit')
            }
            base = parents[0] ?? ''
        } else {
            const before = property(payload, 'before')
            if (typeof before !== 'string' || !/^[0-9a-f]{40}$/.test(before)) {
                throw new UnverifiedEvent('Push base is missing')
            }
            base = before
            git('merge-base', '--is-ancestor', base, checkout)
        }

        // Report both paths in a rename so moves across job boundaries select both jobs.
        const paths = git('diff', '--no-renames', '--name-only', '-z', base, checkout, '--')
        return planForPaths(paths.split('\0').slice(0, -1), event, base)
    } catch (error) {
        if (!(error instanceof UnverifiedEvent)) throw error
        return planForPaths(null, event, '', 'The event diff could not be verified')
    }
}

/** The needs context of the CI passed job, as GitHub passes it in CI_NEEDS. Not trusted. */
type Needs = unknown
export type Row = [job: string, expected: string, result: string]

/** A job's result from the needs context. A missing job or result fails CI passed. */
function resultOf(needs: Needs, job: string): string {
    const result = property(needs, job, 'result')
    if (typeof result !== 'string') throw new Error(`CI_NEEDS has no result for the ${job} job`)
    return result
}

const isJob = (value: unknown): value is Job => (JOBS as readonly unknown[]).includes(value)

/** The plan job's output, checked field by field, since CI passed must not accept a broken plan. */
export function parsePlan(output: unknown): Plan {
    if (typeof output !== 'string') throw new Error('The plan job has no plan output')
    const plan: unknown = JSON.parse(output)
    const jobs = property(plan, 'jobs')
    const { windows, macos, base, reason } = isObject(plan) ? plan : {}
    if (
        !Array.isArray(jobs) ||
        !jobs.every(isJob) ||
        new Set(jobs).size !== jobs.length ||
        typeof windows !== 'boolean' ||
        typeof macos !== 'boolean' ||
        typeof base !== 'string' ||
        typeof reason !== 'string'
    ) {
        throw new Error(`The plan job's output is not a valid plan: ${output}`)
    }
    return { jobs, windows, macos, base, reason }
}

const planOutput = (needs: Needs): Plan => parsePlan(property(needs, 'plan', 'outputs', 'plan'))

/** Each required job's expected and actual result. Any difference fails CI passed. */
export function summaryRows(needs: Needs): Row[] {
    const planResult = resultOf(needs, 'plan')
    if (planResult !== 'success') return [['plan', 'success', planResult]]
    const plan = planOutput(needs)
    return JOBS.map(job => [job, plan.jobs.includes(job) ? 'success' : 'skipped', resultOf(needs, job)])
}

function requiredEnv(name: string): string {
    const value = process.env[name]
    if (value === undefined) throw new Error(`${name} is not set`)
    return value
}

function writeSummary(): number {
    const needs: Needs = JSON.parse(requiredEnv('CI_NEEDS'))
    const rows = summaryRows(needs)
    const lines: string[] = []
    if (resultOf(needs, 'plan') === 'success') {
        const plan = planOutput(needs)
        lines.push(`${plan.reason}. Jobs without matching inputs were skipped.`)
        if (plan.windows) lines.push('\nThe experimental Windows job reports its own result and is not required.')
        if (plan.macos) lines.push('\nThe experimental macOS jobs report their own results and are not required.')
    }
    lines.push('\n| Job | Expected | Result |\n| --- | --- | --- |')
    for (const [job, expected, result] of rows) lines.push(`| ${job} | ${expected} | ${result} |`)
    appendFileSync(requiredEnv('GITHUB_STEP_SUMMARY'), lines.map(line => `${line}\n`).join(''))
    return rows.some(([, expected, result]) => expected !== result) ? 1 : 0
}

function main(args: string[]): number {
    if (args.length === 1 && args[0] === 'summary') return writeSummary()
    const event = requiredEnv('GITHUB_EVENT_NAME')
    const payload: unknown = JSON.parse(readFileSync(requiredEnv('GITHUB_EVENT_PATH'), 'utf8'))
    const plan = planForEvent(event, payload)
    appendFileSync(requiredEnv('GITHUB_OUTPUT'), `plan=${JSON.stringify(plan)}\n`)
    console.log(JSON.stringify(plan, null, 2))
    return 0
}

if (import.meta.main) process.exitCode = main(process.argv.slice(2))
