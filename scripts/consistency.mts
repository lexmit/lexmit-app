// Checks that the versions pinned in different files agree.
//
// - sidecar/engines.json: every engine is well formed, and the catalog engine is supported.
// - package.json pins the catalog engine under its own package name, which the app's own
//   translations and the interface catalog both use.
// - The translation bot calls the Lexmit workflow of that same version, at the reviewed commit
//   of that release.
// - The README has one translation status block, and the paths in lexmit.config.json exist.
// - Bun and Rust are pinned to the same versions everywhere they are named, and @types/bun
//   matches Bun.
//
// Run it with `bun scripts/consistency.mts`. It needs Bun, which parses the workflow's YAML.

import { execFileSync } from 'node:child_process'
import { existsSync, lstatSync, readdirSync, type Dirent, type Stats } from 'node:fs'
import { join } from 'node:path'

import {
    CheckError,
    ROOT,
    byCodeUnit,
    isFileError,
    isObject,
    readJson,
    readText,
    runMain,
    show,
    type Json,
    type JsonObject,
} from './check-support.mts'

const ENGINES = 'sidecar/engines.json'
const WORKFLOW = '.github/workflows/translation-status.yml'
const STATUSES = ['retired', 'supported', 'withdrawn']
const ENGINE_KEYS = new Set([
    'version',
    'package',
    'integrity',
    'protocolAdapter',
    'legacyPathCheck',
    'info',
    'scopedSync',
    'status',
    'advisory',
])
const VERSION = /^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$/
const PACKAGE = /^@[a-z0-9-]+\/lexmit$/
// A SHA-512 digest is 64 bytes, which base64 writes as 86 characters and two = signs.
const INTEGRITY = /^sha512-[A-Za-z0-9+/]{86}==$/
// The commit each Lexmit release is tagged at, checked by hand when a release is bundled. The
// translation bot runs that commit's workflow with write access, so a comment alone is not
// trusted: add the release here after checking its tag on github.com/lexmit/lexmit.
export const LEXMIT_RELEASE_COMMITS: Readonly<Record<string, string>> = {
    '0.5.0': 'b5a36b9dfd60eaded073f7ccc290059b5036b5c0',
}
export const STATUS_START = '<!-- TRANSLATION_STATUS_START -->'
export const STATUS_END = '<!-- TRANSLATION_STATUS_END -->'
const WORKFLOW_PATH = 'lexmit/lexmit/.github/workflows/translation-status.yml'
// GitHub owner and repository names are case-insensitive.
const LEXMIT_REPOSITORY = /^lexmit\/lexmit(?:[/@]|$)/i
const WORKFLOW_USE =
    /^[ \t]*uses:[ \t]*lexmit\/lexmit\/\.github\/workflows\/translation-status\.yml@([0-9a-f]{40})[ \t]+#[ \t]*v(\S+)[ \t]*$/

/** The catalog engine: an engines.json entry whose version is a valid x.y.z. */
export type Engine = JsonObject & { version: string }

const lines = (text: string): string[] => text.split(/\r\n|\n|\r/)
const count = (text: string, part: string): number => text.split(part).length - 1

// Compares x.y.z versions as whole numbers of any size: a longer part is larger, since the
// version pattern allows no leading zeros. The app's Rust code compares them the same way.
function compareVersions(a: string, b: string): number {
    const left = a.split('.')
    const right = b.split('.')
    for (let i = 0; i < 3; i++) {
        const [l = '', r = ''] = [left[i], right[i]]
        if (l.length !== r.length) return l.length - r.length
        if (l !== r) return l < r ? -1 : 1
    }
    return 0
}

const isVersion = (value: unknown): value is string => typeof value === 'string' && VERSION.test(value)
const hasVersion = (value: unknown): value is Engine => isObject(value) && isVersion(value['version'])

export function checkEngines(manifest: Json): [Engine | null, string[]] {
    const errors: string[] = []
    const engines = isObject(manifest) ? manifest['engines'] : undefined
    if (!Array.isArray(engines) || engines.length === 0) {
        return [null, [`${ENGINES}: engines must be a non-empty list`]]
    }
    const versions = new Set<string>()
    engines.forEach((engine, index) => {
        let where = `${ENGINES}: engine ${index + 1}`
        if (!isObject(engine)) {
            errors.push(`${where} must be an object`)
            return
        }
        const unknown = Object.keys(engine)
            .filter(key => !ENGINE_KEYS.has(key))
            .sort(byCodeUnit)
        if (unknown.length) errors.push(`${where} has unknown keys ${unknown.join(', ')}`)
        const version = engine['version']
        if (!isVersion(version)) {
            errors.push(`${where}: version must be an exact x.y.z version`)
        } else if (versions.has(version)) {
            errors.push(`${where}: version ${version} is listed twice`)
        } else {
            versions.add(version)
            where = `${ENGINES}: ${version}`
        }
        const { package: name, integrity, protocolAdapter, status, advisory } = engine
        if (typeof name !== 'string' || !PACKAGE.test(name)) {
            errors.push(`${where}: package must be an npm name like @scope/lexmit`)
        }
        if (typeof integrity !== 'string' || !INTEGRITY.test(integrity)) {
            errors.push(`${where}: integrity must be the npm sha512- digest`)
        }
        if (protocolAdapter !== 'v1') errors.push(`${where}: protocolAdapter must be v1`)
        for (const flag of ['legacyPathCheck', 'info', 'scopedSync']) {
            if (typeof engine[flag] !== 'boolean') errors.push(`${where}: ${flag} must be true or false`)
        }
        if (typeof status !== 'string' || !STATUSES.includes(status)) {
            errors.push(`${where}: status must be one of ${STATUSES.join(', ')}`)
        }
        // The app reads advisory as optional text, so null counts as absent.
        if (advisory != null && typeof advisory !== 'string') {
            errors.push(`${where}: advisory must be text`)
        }
        if (status === 'withdrawn' && !(typeof advisory === 'string' && advisory)) {
            errors.push(`${where}: a withdrawn engine needs an advisory`)
        }
    })

    const listed = engines.filter(hasVersion).map(engine => engine.version)
    if (listed.some((version, index) => index > 0 && compareVersions(listed[index - 1] ?? version, version) > 0)) {
        errors.push(`${ENGINES}: list the engines from oldest to newest`)
    }

    const catalog = isObject(manifest) ? manifest['catalogVersion'] : undefined
    const engine = engines.filter(hasVersion).find(e => e.version === catalog) ?? null
    if (engine === null) {
        errors.push(`${ENGINES}: catalogVersion ${show(catalog)} is not one of the engines`)
    } else if (engine['status'] !== 'supported') {
        errors.push(`${ENGINES}: catalogVersion ${catalog} must be a supported engine`)
    }
    return [engine, errors]
}

// The app reads a project's Lexmit pin from these sections of every tracked package.json.
const PIN_SECTIONS = ['dependencies', 'devDependencies']
const OTHER_SECTIONS = ['optionalDependencies', 'peerDependencies']

/**
 * Checks every package.json in the repository, given as [path, parsed JSON] pairs. The app
 * refuses a project whose manifests disagree, so lexmit-app declares Lexmit exactly once: the
 * catalog engine, in a section the app reads, in the root package.json.
 */
interface Pin {
    path: string
    section: string
    name: string
    version: Json
}

export function checkPackagePin(engine: Engine | null, manifests: [string, Json][]): string[] {
    const expectedName = engine?.['package']
    if (engine === null || typeof expectedName !== 'string' || !PACKAGE.test(expectedName)) return []
    const errors: string[] = []
    const pins: Pin[] = []
    for (const [path, pkg] of manifests) {
        if (!isObject(pkg)) {
            errors.push(`${path} must hold a JSON object`)
            continue
        }
        for (const section of [...PIN_SECTIONS, ...OTHER_SECTIONS]) {
            const declared = pkg[section]
            if (declared === undefined) continue
            if (!isObject(declared)) {
                errors.push(`${path}: ${section} must be an object`)
                continue
            }
            for (const [name, version] of Object.entries(declared)) {
                if (PACKAGE.test(name)) pins.push({ path, section, name, version })
            }
        }
    }
    const [pin] = pins
    const exact =
        pins.length === 1 &&
        pin !== undefined &&
        pin.path === 'package.json' &&
        PIN_SECTIONS.includes(pin.section) &&
        pin.name === expectedName &&
        pin.version === engine.version
    if (!exact) {
        const found =
            pins
                .map(({ path, section, name, version }) => `${path} (${section}) ${name} ${show(version)}`)
                .sort(byCodeUnit)
                .join(', ') || 'none'
        errors.push(
            `package.json must pin exactly ${expectedName} ${engine.version}, the catalog engine, once, under ` +
                `dependencies or devDependencies; found ${found}`
        )
    }
    return errors
}

/**
 * Every tracked package.json. In a Git checkout, Git lists them. Without one, as in the
 * pre-commit hook's snapshot of the index, every file present is tracked, so the walk applies no
 * ignore rules. The walk never follows a linked folder.
 */
export function findManifests(root: string): string[] {
    if (existsSync(join(root, '.git'))) {
        // A hook's Git variables point at another work tree and index, so leave them out.
        const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')))
        const listed = execFileSync('git', ['ls-files', '-z', '--', ':(glob)**/package.json'], { cwd: root, env })
        return listed.toString('utf8').split('\0').filter(Boolean).sort(byCodeUnit)
    }
    const found: string[] = []
    const walk = (relative: string): void => {
        for (const entry of readdirSync(join(root, relative), { withFileTypes: true })) {
            const path = relative ? `${relative}/${entry.name}` : entry.name
            if (entry.isDirectory()) walk(path)
            else if (entry.name === 'package.json') found.push(path)
        }
    }
    walk('')
    return found.sort(byCodeUnit)
}

/** Reads each manifest, refusing links and other special files as the app does. */
function readManifests(root: string, paths: string[]): [string, Json][] {
    return paths.map(path => {
        if (!lstatSync(join(root, path)).isFile()) throw new CheckError(`${path} must be a regular file, not a link`)
        return [path, readJson(root, path)]
    })
}

const jobsOf = (parsed: unknown): JsonObject[] => {
    const jobs = isObject(parsed) ? parsed['jobs'] : undefined
    return isObject(jobs) ? Object.values(jobs).filter(isObject) : []
}
const isLexmit = (value: unknown): value is string => typeof value === 'string' && LEXMIT_REPOSITORY.test(value)
const jobCalls = (parsed: unknown): string[] => jobsOf(parsed).map(job => job['uses']).filter(isLexmit)
const stepCalls = (parsed: unknown): string[] =>
    jobsOf(parsed)
        .flatMap(job => {
            const steps = job['steps']
            return Array.isArray(steps) ? steps.filter(isObject).map(step => step['uses']) : []
        })
        .filter(isLexmit)

/**
 * The parsed workflow decides what runs, and only its text carries the # vX.Y.Z comment, so
 * both must agree: one call into lexmit/lexmit in the parsed YAML, and one line with the comment
 * naming the same commit.
 */
export function checkWorkflow(engine: Engine | null, workflow: string): string[] {
    if (engine === null) return []
    let parsed: unknown
    try {
        parsed = Bun.YAML.parse(workflow)
    } catch (error) {
        return [`${WORKFLOW} is not valid YAML: ${error instanceof Error ? error.message : String(error)}`]
    }
    const failure = [`${WORKFLOW} must call the Lexmit workflow once, as a job, pinned by commit with a # vX.Y.Z comment`]
    const calls = jobCalls(parsed)
    const workflowLines = lines(workflow)
    const commented = workflowLines.flatMap((line, index) => {
        const use = WORKFLOW_USE.exec(line)
        return use ? [{ index, line, commit: use[1] ?? '', version: use[2] ?? '' }] : []
    })
    const [declaration] = commented
    if (!declaration || commented.length !== 1 || calls.length !== 1 || stepCalls(parsed).length) return failure
    const { index, line, commit, version } = declaration
    if (calls[0] !== `${WORKFLOW_PATH}@${commit}`) return failure
    // The commented line must be the job's actual declaration, not text inside a block: change
    // its commit and the parsed call must change with it.
    const probe = '0'.repeat(40) === commit ? 'f'.repeat(40) : '0'.repeat(40)
    workflowLines[index] = line.replace(commit, probe)
    let moved: string[]
    try {
        moved = jobCalls(Bun.YAML.parse(workflowLines.join('\n')))
    } catch {
        return failure
    }
    if (moved.length !== 1 || moved[0] !== `${WORKFLOW_PATH}@${probe}`) return failure
    if (version !== engine.version) {
        return [`${WORKFLOW} calls Lexmit v${version}, but package.json pins ${engine.version}`]
    }
    const expected = Object.hasOwn(LEXMIT_RELEASE_COMMITS, version) ? LEXMIT_RELEASE_COMMITS[version] : undefined
    if (expected === undefined) {
        return [`${WORKFLOW}: add Lexmit ${version}'s release commit to LEXMIT_RELEASE_COMMITS in scripts/consistency.mts`]
    }
    if (commit !== expected) {
        return [`${WORKFLOW} pins ${commit}, which is not the Lexmit v${version} release commit ${expected}`]
    }
    return []
}

// Lexmit's own rule for configured paths: repository relative, forward slashes, no empty or dot
// segments. Each existing component must also be a real file or folder, not a link, and the
// path must be of the expected kind: a file, a directory, or a file that may not exist yet.
type PathKind = 'file' | 'directory' | 'optional-file'

function repositoryPathProblem(root: string, value: unknown, kind: PathKind = 'file'): string | null {
    if (typeof value !== 'string' || value === '') return 'must be a non-empty string'
    if (value.includes('\0')) return `must not contain a NUL character, got ${JSON.stringify(value)}`
    const segments = value.split('/')
    if (
        value.includes('\\') ||
        value.startsWith('/') ||
        /^[A-Za-z]:/.test(value) ||
        segments.some(segment => segment === '' || segment === '.' || segment === '..')
    ) {
        return `must be a repository relative path with forward slashes, got ${JSON.stringify(value)}`
    }
    let path = root
    let stat: Stats | undefined
    for (const [index, segment] of segments.entries()) {
        path = join(path, segment)
        try {
            stat = lstatSync(path)
        } catch (error) {
            // Lexmit creates a missing contributors file and its folders on the bot's first run.
            const missing = isFileError(error) && (error as NodeJS.ErrnoException).code === 'ENOENT'
            return kind === 'optional-file' && missing ? null : 'must name a path in the repository'
        }
        if (stat.isSymbolicLink()) return `must not go through a link, but ${JSON.stringify(value)} does`
        if (index < segments.length - 1 && !stat.isDirectory()) return 'must name a path in the repository'
    }
    if (!stat || (kind === 'directory' ? !stat.isDirectory() : !stat.isFile())) {
        return `must name a ${kind === 'directory' ? 'folder' : 'file'}`
    }
    return null
}

const CONTRIBUTORS_FILE = 'translation-contributors.generated.json'

// Every link inside a folder, which is never followed.
const sortedEntries = (root: string, relative: string): Dirent[] =>
    readdirSync(join(root, relative), { withFileTypes: true }).sort((a, b) => byCodeUnit(a.name, b.name))

function linksBelow(root: string, relative: string): string[] {
    return sortedEntries(root, relative).flatMap(entry => {
        const path = `${relative}/${entry.name}`
        if (entry.isSymbolicLink()) return [path]
        return entry.isDirectory() ? linksBelow(root, path) : []
    })
}

// Lexmit writes <language>.svg and legend/<state>.svg there. Missing or stale images are fine,
// since the bot regenerates them, but a path of the wrong kind stops it.
function statusShapeProblems(root: string, directory: string): string[] {
    const problems: string[] = []
    const visit = (relative: string): void => {
        for (const entry of sortedEntries(root, relative)) {
            const path = `${relative}/${entry.name}`
            if (entry.isSymbolicLink()) continue
            if (relative === directory && entry.name === 'legend' && !entry.isDirectory()) {
                problems.push(`${path} must be a folder`)
            } else if (entry.name.endsWith('.svg') && !entry.isFile()) {
                problems.push(`${path} must be a file`)
            } else if (entry.isDirectory()) {
                visit(path)
            }
        }
    }
    visit(directory)
    return problems
}

export function checkPresentation(root: string, config: JsonObject, readme: string): string[] {
    const errors: string[] = []
    const name = typeof config['readme'] === 'string' ? config['readme'] : 'The README'
    if (
        count(readme, STATUS_START) !== 1 ||
        count(readme, STATUS_END) !== 1 ||
        readme.indexOf(STATUS_START) > readme.indexOf(STATUS_END)
    ) {
        errors.push(`${name} must contain one ${STATUS_START} line followed by one ${STATUS_END} line`)
    }
    const kinds: Record<string, PathKind> = {
        readme: 'file',
        translationGuide: 'file',
        statusAssetDir: 'directory',
        localeDir: 'directory',
        // The translation bot creates it on its first run.
        contributorsFile: 'optional-file',
    }
    for (const [key, kind] of Object.entries(kinds)) {
        const problem = repositoryPathProblem(root, config[key], kind)
        if (problem) errors.push(`lexmit.config.json: ${key} ${problem}`)
    }
    // The bot overwrites this file, so it may only be the one the hook and CI watch.
    if (config['contributorsFile'] !== CONTRIBUTORS_FILE) {
        errors.push(`lexmit.config.json: contributorsFile must be ${CONTRIBUTORS_FILE}, which the translation bot writes`)
    }
    // The bot also rewrites every status image and refuses to write through a link.
    const statusAssetDir = config['statusAssetDir']
    if (typeof statusAssetDir === 'string' && !repositoryPathProblem(root, statusAssetDir, 'directory')) {
        for (const link of linksBelow(root, statusAssetDir)) {
            errors.push(`${link} must be a regular file or folder, not a link`)
        }
        errors.push(...statusShapeProblems(root, statusAssetDir))
    }
    return errors
}

const firstMatch = (text: string, pattern: RegExp): string | undefined =>
    lines(text)
        .map(line => pattern.exec(line)?.[1])
        .find(value => value !== undefined)

export function checkToolchains(pkg: JsonObject, buildScript: string, toolchain: string, windowsScript: string): string[] {
    const errors: string[] = []
    const packageManager = pkg['packageManager']
    const bunVersion = /^bun@(\S+)$/.exec(typeof packageManager === 'string' ? packageManager : '')?.[1]
    const scripts: [string, string][] = [
        ['sidecar/build.sh', buildScript],
        ['scripts/package-windows.sh', windowsScript],
    ]
    for (const [name, script] of scripts) {
        const required = firstMatch(script, /^[ \t]*([0-9.]+)\) ;;$/)
        if (bunVersion === undefined || required !== bunVersion) {
            errors.push(`package.json packageManager and ${name} must require the same Bun version`)
        }
    }
    // Type definitions for another Bun would describe APIs the scripts don't run on.
    const devDependencies = pkg['devDependencies']
    const types = isObject(devDependencies) ? devDependencies['@types/bun'] : undefined
    if (bunVersion === undefined || types !== bunVersion) {
        errors.push(`package.json must pin @types/bun to the Bun version in packageManager, found ${show(types)}`)
    }
    const channel = firstMatch(toolchain, /^channel = "([^"]+)"$/)
    const windows = firstMatch(windowsScript, /^rust=(\S+)$/)
    if (channel === undefined || channel !== windows) {
        errors.push('rust-toolchain.toml and scripts/package-windows.sh must pin the same Rust version')
    }
    return errors
}

export function check(root: string = ROOT): Engine {
    if (!lstatSync(join(root, 'package.json')).isFile()) throw new CheckError('package.json must be a regular file, not a link')
    const pkg = readJson(root, 'package.json')
    if (!isObject(pkg)) throw new CheckError('package.json must hold an object')
    const [engine, errors] = checkEngines(readJson(root, ENGINES))
    errors.push(...checkPackagePin(engine, readManifests(root, findManifests(root))))
    errors.push(...checkWorkflow(engine, readText(root, WORKFLOW)))
    const config = readJson(root, 'lexmit.config.json')
    if (!isObject(config)) throw new CheckError('lexmit.config.json must hold an object')
    // Read the README only through a path that passes Lexmit's rules.
    const readmePath = config['readme']
    const readme = typeof readmePath === 'string' && !repositoryPathProblem(root, readmePath) ? readText(root, readmePath) : ''
    errors.push(...checkPresentation(root, config, readme))
    errors.push(
        ...checkToolchains(
            pkg,
            readText(root, 'sidecar/build.sh'),
            readText(root, 'rust-toolchain.toml'),
            readText(root, 'scripts/package-windows.sh')
        )
    )
    if (errors.length || engine === null) throw new CheckError(errors.join('\n'))
    return engine
}

runMain(import.meta, {
    usage: 'bun scripts/consistency.mts',
    acceptsArgs: args => args.length === 0,
    failure: 'Consistency check failed:',
    run: () => {
        const engine = check()
        return `Versions agree: the app and its translation bot use ${show(engine['package'])} ${engine.version}.`
    },
})
