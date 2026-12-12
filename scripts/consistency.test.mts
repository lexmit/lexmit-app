import { afterEach, describe, expect, test } from 'bun:test'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'

import { CheckError, ROOT, type Json } from './check-support.mts'
import {
    STATUS_END,
    STATUS_START,
    check,
    checkEngines,
    checkPackagePin,
    findManifests,
    checkPresentation,
    checkToolchains,
    checkWorkflow,
} from './consistency.mts'

type EngineEntry = { version: string; package: string; status: string; [key: string]: Json }
type Manifest = { engines: EngineEntry[]; catalogVersion: Json; [key: string]: Json }

const fail = (message: string): never => {
    throw new Error(message)
}
const MANIFEST = JSON.parse(readFileSync(join(ROOT, 'sidecar/engines.json'), 'utf8')) as Manifest
const CATALOG: EngineEntry =
    MANIFEST.engines.find(e => e.version === MANIFEST.catalogVersion) ?? fail('engines.json has no catalog engine')
const SHA = 'b5a36b9dfd60eaded073f7ccc290059b5036b5c0'
const manifest = (path: string, pkg: Json): [string, Json] => [path, pkg]

const workflow = (version: string, sha: string = SHA): string =>
    `jobs:\n  update:\n    uses: lexmit/lexmit/.github/workflows/translation-status.yml@${sha} # v${version}\n`

describe('checkEngines', () => {
    test('the bundled manifest is valid', () => {
        const [engine, errors] = checkEngines(MANIFEST)
        expect(errors).toEqual([])
        expect(engine?.version).toBe(CATALOG.version)
    })

    const errorsAfter = (change: (m: Manifest) => void): string => {
        const copy = structuredClone(MANIFEST)
        change(copy)
        return checkEngines(copy)[1].join('\n')
    }
    const setField = (index: number, key: string, value: Json) => (m: Manifest) => {
        const engine = m.engines[index] ?? fail(`no engine ${index}`)
        engine[key] = value
    }

    test.each([
        [setField(0, 'version', '0.3'), 'exact x.y.z'],
        [setField(0, 'version', '0.3٣.0'), 'exact x.y.z'],
        [setField(1, 'version', MANIFEST.engines[0]?.version ?? ''), 'listed twice'],
        [setField(0, 'package', 'lexmit'), 'npm name'],
        [setField(0, 'integrity', 'sha512-short'), 'sha512- digest'],
        [setField(0, 'protocolAdapter', 'v2'), 'protocolAdapter'],
        [setField(0, 'info', 'yes'), 'info must be true or false'],
        [setField(0, 'status', 'old'), 'status must be one of'],
        [setField(0, 'status', 'withdrawn'), 'needs an advisory'],
        [setField(0, 'advisory', ['Use 0.5.0.']), 'advisory must be text'],
        [(m: Manifest) => (m.catalogVersion = { toString: null }), 'not one of the engines'],
        [setField(0, 'extra', 1), 'unknown keys extra'],
        [m => m.engines.reverse(), 'oldest to newest'],
        [m => (m.catalogVersion = '9.9.9'), 'not one of the engines'],
    ])('rejects %#: %p', (change, message) => {
        expect(errorsAfter(change)).toContain(message)
    })

    test('versions of any size are ordered as numbers', () => {
        const manifest = structuredClone(MANIFEST)
        manifest.engines = [
            { ...CATALOG, version: '1.9007199254740993.0', status: 'retired' },
            { ...CATALOG, version: '1.9007199254740992.0' },
        ]
        manifest.catalogVersion = '1.9007199254740992.0'
        expect(checkEngines(manifest)[1]).toEqual([`sidecar/engines.json: list the engines from oldest to newest`])
    })

    test('an explicit null advisory counts as absent', () => {
        const copy = structuredClone(MANIFEST)
        const first = copy.engines[0] ?? fail('no engines')
        first['advisory'] = null
        expect(checkEngines(copy)[1]).toEqual([])
    })

    test('versions are ordered as numbers, not text', () => {
        const manifest = structuredClone(MANIFEST)
        manifest.engines = [
            { ...CATALOG, version: '0.9.0', status: 'retired' },
            { ...CATALOG, version: '0.10.0' },
        ]
        manifest.catalogVersion = '0.10.0'
        expect(checkEngines(manifest)[1]).toEqual([])
    })

    test('the catalog engine must be supported', () => {
        const retire = (m: Manifest): void => {
            for (const engine of m.engines) {
                if (engine.version === m.catalogVersion) engine.status = 'retired'
            }
        }
        expect(errorsAfter(retire)).toContain('must be a supported engine')
    })

    test('a manifest that is not an object is reported', () => {
        expect(checkEngines([])[1][0]).toContain('non-empty list')
    })
})

describe('checkPackagePin', () => {
    const root = (pkg: Json): [string, Json][] => [manifest('package.json', pkg)]
    const good = { devDependencies: { [CATALOG.package]: CATALOG.version } }

    test('the pin must be the catalog engine under its name, once, at the root', () => {
        expect(checkPackagePin(CATALOG, root(good))).toEqual([])
        expect(checkPackagePin(CATALOG, root({ dependencies: good.devDependencies }))).toEqual([])
        expect(checkPackagePin(CATALOG, [...root(good), manifest('docs/example/package.json', { name: 'example' })])).toEqual([])
    })

    test.each<Json>([
        { devDependencies: { [CATALOG.package]: '0.0.1' } },
        { devDependencies: { '@shulha/lexmit': CATALOG.version } },
        { devDependencies: { [CATALOG.package]: CATALOG.version, '@shulha/lexmit': '0.4.0' } },
        { dependencies: { [CATALOG.package]: '0.4.0' }, devDependencies: { [CATALOG.package]: CATALOG.version } },
        { devDependencies: { [CATALOG.package]: [CATALOG.version] } },
        { devDependencies: { [CATALOG.package]: { toString: null } } },
        { peerDependencies: { [CATALOG.package]: CATALOG.version } },
        { optionalDependencies: { [CATALOG.package]: CATALOG.version } },
        { ...good, peerDependencies: { [CATALOG.package]: CATALOG.version } },
        {},
    ])('rejects %p', (pkg: Json) => {
        expect(checkPackagePin(CATALOG, root(pkg)).length).toBeGreaterThan(0)
    })

    test('a nested package.json may not declare Lexmit, since the app reads every one', () => {
        const nested = manifest('docs/example/package.json', { devDependencies: { '@shulha/lexmit': '0.4.0' } })
        expect(checkPackagePin(CATALOG, [...root(good), nested])[0]).toContain('docs/example/package.json')
        const same = manifest('crates/x/package.json', good)
        expect(checkPackagePin(CATALOG, [...root(good), same]).length).toBe(1)
        const notObject = manifest('x/package.json', [])
        expect(checkPackagePin(CATALOG, [...root(good), notObject])).toEqual(['x/package.json must hold a JSON object'])
    })

    test('a section that is not an object is named', () => {
        const pkg = { dependencies: [], devDependencies: { [CATALOG.package]: CATALOG.version } }
        expect(checkPackagePin(CATALOG, root(pkg))).toEqual(['package.json: dependencies must be an object'])
    })

    test('an invalid catalog package is left to the engine check', () => {
        expect(checkPackagePin({ ...CATALOG, package: { toString: null } }, root(good))).toEqual([])
    })
})

describe('findManifests', () => {
    test('Git lists the tracked manifests of a checkout', () => {
        expect(findManifests(ROOT)).toContain('package.json')
        // Installed by bun install, so present locally but never tracked.
        expect(findManifests(ROOT)).not.toContain('node_modules/@lexmit/lexmit/package.json')
    })

    test('without Git, every file counts and linked folders are not followed', () => {
        const dir = mkdtempSync(join(tmpdir(), 'lexmit-app-manifests-'))
        try {
            for (const path of ['package.json', 'docs/a/package.json', 'node_modules/x/package.json']) {
                mkdirSync(dirname(join(dir, path)), { recursive: true })
                writeFileSync(join(dir, path), '{}')
            }
            symlinkSync('docs', join(dir, 'linked'))
            expect(findManifests(dir)).toEqual(['docs/a/package.json', 'node_modules/x/package.json', 'package.json'])
        } finally {
            rmSync(dir, { recursive: true, force: true })
        }
    })
})

describe('checkWorkflow', () => {
    test('the workflow must call the same version at its release commit', () => {
        expect(checkWorkflow(CATALOG, workflow(CATALOG.version))).toEqual([])
        expect(checkWorkflow(CATALOG, workflow('0.4.0'))[0]).toContain('calls Lexmit v0.4.0')
        const tag = workflow(CATALOG.version).replace(`@${SHA} # v${CATALOG.version}`, `@v${CATALOG.version}`)
        expect(checkWorkflow(CATALOG, tag)[0]).toContain('pinned by commit')
        expect(checkWorkflow(CATALOG, workflow('0.5.0').repeat(2))[0]).toContain('once')
        expect(checkWorkflow(CATALOG, workflow('0.5.0', 'a'.repeat(40)))[0]).toContain(
            'not the Lexmit v0.5.0 release commit'
        )
        const unknown = { ...CATALOG, version: '9.9.9' }
        expect(checkWorkflow(unknown, workflow('9.9.9'))[0]).toContain('LEXMIT_RELEASE_COMMITS')
        // A Unicode line separator is not a YAML line break, so this is still a comment.
        expect(checkWorkflow(CATALOG, `# note\u2028${workflow('0.5.0').split('\n')[2]}\n`)[0]).toContain('once')
        const alsoByTag = `${workflow('0.5.0')}  other:\n    uses: lexmit/lexmit/.github/workflows/translation-status.yml@v0.5.0\n`
        expect(checkWorkflow(CATALOG, alsoByTag)[0]).toContain('once')
        expect(checkWorkflow(CATALOG, workflow('0.5.0').replaceAll('\n', '\r\n'))).toEqual([])
        // The parsed YAML decides what runs: a comment line inside a block scalar doesn't count.
        const hidden = [
            'jobs:',
            '  update:',
            '    name: |',
            `      uses: lexmit/lexmit/.github/workflows/translation-status.yml@${SHA} # v0.5.0`,
            '    uses: "lexmit\\u002flexmit/.github/workflows/translation-status.yml@v0.5.0"',
            '',
        ].join('\n')
        expect(checkWorkflow(CATALOG, hidden)[0]).toContain('once')
        const otherCase = `${workflow('0.5.0')}  other:\n    uses: Lexmit/Lexmit/.github/workflows/translation-status.yml@v0.5.0\n`
        expect(checkWorkflow(CATALOG, otherCase)[0]).toContain('once')
        const inStep = `${workflow('0.5.0')}  other:\n    steps:\n      - uses: lexmit/lexmit@v0.5.0\n`
        expect(checkWorkflow(CATALOG, inStep)[0]).toContain('once')
        expect(checkWorkflow(CATALOG, 'jobs: [')[0]).toContain('not valid YAML')
        // A step is not a reusable workflow call, even when it names the reviewed commit.
        const asStep = ['jobs:', '  update:', '    runs-on: ubuntu-24.04', '    steps:',
            `      - uses: lexmit/lexmit/.github/workflows/translation-status.yml@${SHA} # v0.5.0`, ''].join('\n')
        expect(checkWorkflow(CATALOG, asStep)[0]).toContain('once, as a job')
        // The comment sits in a block while an uncommented line is the real declaration.
        const misplaced = ['jobs:', '  update:', '    name: |',
            `      uses: lexmit/lexmit/.github/workflows/translation-status.yml@${SHA} # v0.5.0`,
            `    uses: lexmit/lexmit/.github/workflows/translation-status.yml@${SHA}`, ''].join('\n')
        expect(checkWorkflow(CATALOG, misplaced)[0]).toContain('once, as a job')
        const inherited = { ...CATALOG, version: 'constructor' }
        expect(checkWorkflow(inherited, workflow('constructor'))[0]).toContain('LEXMIT_RELEASE_COMMITS')
    })
})

describe('checkToolchains', () => {
    const types = { '@types/bun': '1.4.5' }
    const pkg = { packageManager: 'bun@1.4.5', devDependencies: types }
    const build = 'case "$(bun --version)" in\n  1.4.5) ;;\n'
    const toolchain = 'channel = "1.100.1"\n'
    const windows = `rust=1.100.1\n${build}`

    test('Bun and Rust versions must match', () => {
        expect(checkToolchains(pkg, build, toolchain, windows)).toEqual([])
        const newerBun = { packageManager: 'bun@1.4.6', devDependencies: types }
        expect(checkToolchains(newerBun, build, toolchain, windows)[0]).toContain('Bun')
        expect(checkToolchains(pkg, build, toolchain, `rust=1.99.0\n${build}`)[0]).toContain('Rust')
        const otherBun = windows.replace('1.4.5)', '1.4.4)')
        expect(checkToolchains(pkg, build, toolchain, otherBun)[0]).toContain('package-windows.sh')
        expect(checkToolchains({ packageManager: 5, devDependencies: types }, build, toolchain, windows)[0]).toContain('Bun')
    })

    test.each<Json>([{}, { '@types/bun': '1.4.4' }, { '@types/bun': '^1.4.5' }])(
        '@types/bun must match the Bun version: %p',
        devDependencies => {
            const errors = checkToolchains({ packageManager: 'bun@1.4.5', devDependencies }, build, toolchain, windows)
            expect(errors).toEqual([expect.stringContaining('@types/bun')])
        }
    )
})

describe('checkPresentation', () => {
    const config = JSON.parse(readFileSync(join(ROOT, 'lexmit.config.json'), 'utf8'))
    const block = `${STATUS_START}\n${STATUS_END}\n`

    test('one status block and existing paths', () => {
        expect(checkPresentation(ROOT, config, block)).toEqual([])
        expect(checkPresentation(ROOT, { ...config, statusAssetDir: 'assets/nowhere' }, block)[0]).toContain(
            'statusAssetDir'
        )
    })

    test.each([
        ['/README.md', 'repository relative'],
        ['..', 'repository relative'],
        ['missing/../locales', 'repository relative'],
        ['C:/README.md', 'repository relative'],
        ['locales\\README.md', 'repository relative'],
        ['', 'non-empty string'],
        [5, 'non-empty string'],
    ])('rejects the path %p', (path, message) => {
        expect(checkPresentation(ROOT, { ...config, translationGuide: path }, block)[0]).toContain(message)
    })

    test.each([
        ['statusAssetDir', 'README.md', 'must name a folder'],
        ['localeDir', 'locales/en.json', 'must name a folder'],
        ['readme', 'locales', 'must name a file'],
        ['translationGuide', 'README.md/x', 'must name a path'],
        ['contributorsFile', '../contributors.json', 'repository relative'],
    ])('%s %p has the wrong kind or location', (key, path, message) => {
        expect(checkPresentation(ROOT, { ...config, [key]: path }, block).join('\n')).toContain(message)
    })

    test('the contributors file may not exist yet', () => {
        // The bot creates it on its first run; this checkout may or may not have it.
        expect(checkPresentation(ROOT, { ...config, contributorsFile: 'translation-contributors.generated.json' }, block)).toEqual([])
    })

    test.each([
        ['Cargo.toml', 'must be translation-contributors.generated.json'],
        ['credits/generated.json', 'must be translation-contributors.generated.json'],
        ['locales/credits.json', 'must be translation-contributors.generated.json'],
        ['README.md/credits.json', 'must name a path'],
        ['credits/bad\0.json', 'NUL character'],
    ])('the contributors file %p is refused', (path, message) => {
        expect(checkPresentation(ROOT, { ...config, contributorsFile: path }, block).join('\n')).toContain(message)
    })

    test('a status image may not be a link', () => {
        const root = mkdtempSync(join(tmpdir(), 'lexmit-app-status-'))
        try {
            for (const path of ['README.md', 'locales/README.md']) {
                mkdirSync(dirname(join(root, path)), { recursive: true })
                writeFileSync(join(root, path), '')
            }
            mkdirSync(join(root, 'assets/i18n/status/legend'), { recursive: true })
            writeFileSync(join(root, 'assets/i18n/status/en.svg'), '<svg/>')
            expect(checkPresentation(root, config, block)).toEqual([])
            symlinkSync('en.svg', join(root, 'assets/i18n/status/ru.svg'))
            symlinkSync('../en.svg', join(root, 'assets/i18n/status/legend/review.svg'))
            expect(checkPresentation(root, config, block)).toEqual([
                'assets/i18n/status/legend/review.svg must be a regular file or folder, not a link',
                'assets/i18n/status/ru.svg must be a regular file or folder, not a link',
            ])
        } finally {
            rmSync(root, { recursive: true, force: true })
        }
    })

    test('status images must be files and legend a folder', () => {
        const root = mkdtempSync(join(tmpdir(), 'lexmit-app-status-'))
        try {
            for (const path of ['README.md', 'locales/README.md', 'assets/i18n/status/legend']) {
                mkdirSync(dirname(join(root, path)), { recursive: true })
                writeFileSync(join(root, path), '')
            }
            mkdirSync(join(root, 'assets/i18n/status/ru.svg'))
            writeFileSync(join(root, 'assets/i18n/status/ru.svg/.gitkeep'), '')
            expect(checkPresentation(root, config, block)).toEqual([
                'assets/i18n/status/legend must be a folder',
                'assets/i18n/status/ru.svg must be a file',
            ])
        } finally {
            rmSync(root, { recursive: true, force: true })
        }
    })

    test('a configured path may not go through a link', () => {
        const root = mkdtempSync(join(tmpdir(), 'lexmit-app-links-'))
        try {
            mkdirSync(join(root, 'real'))
            symlinkSync('real', join(root, 'linked'))
            expect(checkPresentation(root, { ...config, localeDir: 'linked' }, block).join('\n')).toContain(
                'must not go through a link'
            )
        } finally {
            rmSync(root, { recursive: true, force: true })
        }
    })

    test.each(['', STATUS_START, block.repeat(2), `${STATUS_END}\n${STATUS_START}\n`])('rejects %p', readme => {
        expect(checkPresentation(ROOT, config, readme)[0]).toContain('must contain one')
    })
})

describe('check', () => {
    let root: string | undefined
    afterEach(() => root && rmSync(root, { recursive: true, force: true }))

    test('the repository passes', () => {
        expect(check().version).toBe(CATALOG.version)
    })

    test('errors are reported together', () => {
        root = mkdtempSync(join(tmpdir(), 'lexmit-app-consistency-'))
        for (const path of [
            'package.json',
            'sidecar/engines.json',
            'sidecar/build.sh',
            'rust-toolchain.toml',
            'scripts/package-windows.sh',
            '.github/workflows/translation-status.yml',
            'lexmit.config.json',
            'README.md',
            'locales/README.md',
            '.gitignore',
        ]) {
            mkdirSync(dirname(join(root, path)), { recursive: true })
            copyFileSync(join(ROOT, path), join(root, path))
        }
        mkdirSync(join(root, 'assets/i18n/status'), { recursive: true })
        mkdirSync(join(root, 'locales'), { recursive: true })
        expect(check(root).version).toBe(CATALOG.version)

        mkdirSync(join(root, 'docs/example'), { recursive: true })
        writeFileSync(join(root, 'docs/example/package.json'), '{"devDependencies": {"@shulha/lexmit": "0.4.0"}}')
        expect(() => check(root)).toThrow('docs/example/package.json (devDependencies) @shulha/lexmit 0.4.0')
        rmSync(join(root, 'docs/example/package.json'))
        symlinkSync('../../lexmit.config.json', join(root, 'docs/example/package.json'))
        expect(() => check(root)).toThrow('docs/example/package.json must be a regular file, not a link')
        rmSync(join(root, 'docs'), { recursive: true })

        writeFileSync(join(root, '.github/workflows/translation-status.yml'), workflow('0.4.0'))
        writeFileSync(join(root, 'rust-toolchain.toml'), 'channel = "1.99.0"\n')
        expect(() => check(root)).toThrow(CheckError)
        expect(() => check(root)).toThrow(/calls Lexmit v0\.4\.0[\s\S]*same Rust version/)

        writeFileSync(join(root, 'package.json'), '{"name": ')
        expect(() => check(root)).toThrow('package.json is not valid JSON')
        writeFileSync(join(root, 'package.json'), Buffer.from([0x7b, 0xff, 0x7d]))
        expect(() => check(root)).toThrow('package.json is not valid UTF-8')
    })

    test('a missing README is reported, not thrown as a crash', () => {
        root = mkdtempSync(join(tmpdir(), 'lexmit-app-consistency-'))
        for (const path of ['package.json', 'sidecar/engines.json', 'sidecar/build.sh', 'rust-toolchain.toml',
            'scripts/package-windows.sh', '.github/workflows/translation-status.yml', 'lexmit.config.json',
            '.gitignore']) {
            mkdirSync(dirname(join(root, path)), { recursive: true })
            copyFileSync(join(ROOT, path), join(root, path))
        }
        expect(() => check(root)).toThrow(/readme must name a path/)
    })
})
