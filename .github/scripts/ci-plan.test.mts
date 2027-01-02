import { describe, expect, test } from 'bun:test'
import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { devNull, tmpdir } from 'node:os'
import { join } from 'node:path'

import { JOBS, parsePlan, planForEvent, planForPaths, summaryRows, type Job, type Plan } from './ci-plan.mts'

describe('planForPaths', () => {
    test('docs skip every job', () => {
        const plan = planForPaths(['CONTRIBUTING.md', 'docs/workspace-design.md', 'LICENSE'], 'pull_request')
        expect(plan.jobs).toEqual([])
        expect(plan.windows).toBe(false)
        expect(plan.macos).toBe(false)
    })

    test('change entries run only the changelog', () => {
        expect(planForPaths(['.changes/fix.md', 'CHANGELOG.md'], 'pull_request').jobs).toEqual(['changelog'])
    })

    test('Lexmit outputs do not build the app', () => {
        const plan = planForPaths(
            ['README.md', 'assets/i18n/status/ru.svg', 'translation-contributors.generated.json'],
            'push'
        )
        // The README's status markers are also checked by the quick static job.
        expect(plan.jobs).toEqual(['translations', 'static'])
        expect(plan.windows).toBe(false)
        expect(plan.macos).toBe(false)
    })

    test.each(['locales/en.json', 'locales/ru.json'])('locales also build the app: %s', path => {
        const plan = planForPaths([path], 'pull_request')
        expect(plan.jobs).toEqual(['translations', 'native'])
        expect(plan.windows).toBe(true)
        expect(plan.macos).toBe(true)
    })

    test.each([
        'crates/desktop/src/main.rs',
        'vendor/gpui_renderer_d3d11/src/directx_renderer.rs',
        'sidecar/engines.json',
        'sidecar/prepare.mts',
        'rust-toolchain.toml',
        '.cargo/config.toml',
        'scripts/catalogs.mts',
    ])('Rust and sidecar changes run static and native: %s', path => {
        const plan = planForPaths([path], 'pull_request')
        expect(plan.jobs).toEqual(['static', 'native'])
        expect(plan.windows).toBe(true)
        expect(plan.macos).toBe(true)
    })

    test.each([
        'Cargo.toml',
        'crates/desktop/Cargo.toml',
        'crates/lexmit-protocol/Cargo.toml',
        'crates/lexmit-session/Cargo.toml',
        'vendor/gpui_renderer_d3d11/Cargo.toml',
    ])('crate manifests run dependency review: %s', path => {
        expect(planForPaths([path], 'pull_request').jobs).toEqual(['static', 'native', 'dependency-review'])
    })

    // These feed the README status block and the paths the consistency check reads.
    test.each([
        'README.md',
        'lexmit.config.json',
        'locales/README.md',
        'assets/i18n/status/ru.svg',
        'assets/i18n/status/legend/accepted.svg',
        'translation-contributors.generated.json',
    ])('presentation inputs also run static: %s', path => {
        expect(planForPaths([path], 'pull_request').jobs).toEqual(['translations', 'static'])
    })

    test.each([
        'scripts/consistency.mts',
        'scripts/consistency.test.mts',
        'scripts/package-windows.sh',
        'scripts/package-macos.sh',
        'scripts/macos/Info.plist',
        'scripts/windows/review-fixture.sh',
        'scripts/windows/preload-marker.mts',
        'scripts/windows/decoy-git.rs',
        'scripts/windows/check-decoy.sh',
        '.githooks/pre-commit',
        '.githooks/commit-msg',
        'scripts/commit-message.mts',
        'scripts/commit-message.test.mts',
        '.gitattributes',
        'tsconfig.json',
        'scripts/install-hooks.mts',
        'scripts/checks.sh',
    ])('repository tooling runs only static: %s', path => {
        expect(planForPaths([path], 'pull_request').jobs).toEqual(['static'])
    })

    test.each(['scripts/changes.mts', 'scripts/changes.test.mts', 'scripts/check-support.mts'])(
        'the change checker also runs the changelog: %s',
        path => {
            expect(planForPaths([path], 'pull_request').jobs).toEqual(['changelog', 'static'])
        }
    )

    test('nested manifests are checked even under docs', () => {
        expect(planForPaths(['docs/example/package.json'], 'pull_request').jobs).toEqual(['static', 'dependency-review'])
        expect(planForPaths(['docs/example/package.json'], 'push').jobs).toEqual(['static'])
    })

    test.each<[string, Job[]]>([
        ['locales/package.json', ['translations', 'static', 'native', 'dependency-review']],
        ['.changes/package.json', ['changelog', 'static', 'dependency-review']],
        ['crates/desktop/package.json', ['static', 'native', 'dependency-review']],
    ])('nested manifests keep their folder jobs: %s', (path, jobs) => {
        expect(planForPaths([path], 'pull_request').jobs).toEqual(jobs)
    })

    test.each(['scripts/new-tool.mts', 'scripts/changes.mjs'])('unknown scripts run everything: %s', path => {
        expect(planForPaths([path], 'pull_request').jobs).toContain('native')
    })

    test.each<[string, Job[]]>([
        ['Cargo.lock', ['static', 'native']],
        ['Cargo.toml', ['static', 'native']],
        ['package.json', ['translations', 'static', 'native']],
        ['bun.lock', ['translations', 'static', 'native']],
    ])('dependency review only runs before merge: %s', (path, pushedJobs) => {
        expect(planForPaths([path], 'pull_request').jobs).toEqual([...pushedJobs, 'dependency-review'])
        expect(planForPaths([path], 'push').jobs).toEqual(pushedJobs)
    })

    test('mixed paths combine jobs', () => {
        const plan = planForPaths(['.changes/fix.md', 'crates/desktop/src/main.rs'], 'push')
        expect(plan.jobs).toEqual(['changelog', 'static', 'native'])
    })

    test.each(['new-input.json', 'bunfig.toml', '.github/scripts/ci-plan.mts', '.github/workflows/ci.yml'])(
        'unknown, Bun configuration and CI paths select the full suite: %s',
        path => {
            const plan = planForPaths([path], 'pull_request')
            expect(plan.jobs).toEqual([...JOBS])
            expect(plan.windows).toBe(true)
            expect(plan.macos).toBe(true)
        }
    )

    test('the plan keeps its key order, which the output line and summary print', () => {
        expect(Object.keys(planForPaths([], 'push'))).toEqual(['jobs', 'windows', 'macos', 'base', 'reason'])
        expect(Object.keys(planForPaths(null, 'push'))).toEqual(['jobs', 'windows', 'macos', 'base', 'reason'])
    })
})

describe('planForEvent', () => {
    test.each(['workflow_dispatch', 'schedule'])('a %s run selects everything but PR review', event => {
        const plan = planForEvent(event, {})
        expect(plan.jobs).toEqual(JOBS.filter(job => job !== 'dependency-review'))
        expect(plan.reason).toBe('Scheduled or manual run')
    })

    // A throwaway repository, with a hook's Git variables left out of the setup commands.
    type Git = (...args: (string | Buffer)[]) => string
    function withRepository(build: (git: Git, cwd: string) => void): void {
        const cwd = mkdtempSync(join(tmpdir(), 'lexmit-app-ci-plan-'))
        const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')))
        // A Buffer argument is the command's standard input.
        const git: Git = (...args) => {
            const input = args.find(arg => Buffer.isBuffer(arg)) ?? Buffer.alloc(0)
            const strings = args.filter(arg => typeof arg === 'string')
            return execFileSync('git', strings, { cwd, env, input, stdio: ['pipe', 'pipe', 'ignore'] }).toString('utf8').trim()
        }
        try {
            // Push bases are SHA-1 commits, whatever a contributor's init.defaultObjectFormat says.
            git('init', '--object-format=sha1', '-b', 'main')
            git('config', 'user.email', 'test@example.com')
            git('config', 'user.name', 'CI test')
            git('config', 'commit.gpgsign', 'false')
            git('config', 'core.hooksPath', devNull)
            build(git, cwd)
        } finally {
            rmSync(cwd, { recursive: true, force: true })
        }
    }

    test('the merge result and the push select both sides of a rename', () => {
        withRepository((git, cwd) => {
            mkdirSync(join(cwd, '.changes'))
            writeFileSync(join(cwd, '.changes/fix.md'), 'entry\n')
            git('add', '.')
            git('commit', '-m', 'Base')
            const originalBase = git('rev-parse', 'HEAD')
            git('checkout', '-b', 'topic')
            mkdirSync(join(cwd, 'crates'))
            git('mv', '.changes/fix.md', 'crates/fix.rs')
            git('commit', '-m', 'Move the file')
            const head = git('rev-parse', 'HEAD')
            git('checkout', 'main')
            git('commit', '--allow-empty', '-m', 'Advance main')
            const actualBase = git('rev-parse', 'HEAD')
            git('merge', '--no-ff', '-m', 'Test merge', 'topic')
            const checkout = { cwd, sha: git('rev-parse', 'HEAD') }

            const pr = planForEvent('pull_request', { pull_request: { head: { sha: head } } }, checkout)
            expect(pr).toEqual(planForEvent('push', { before: actualBase }, checkout))
            expect(pr.base).toBe(actualBase)
            expect(pr.jobs).toEqual(['changelog', 'static', 'native'])

            const wrongHead = planForEvent('pull_request', { pull_request: { head: { sha: originalBase } } }, checkout)
            // GitHub always sends an object, but a missing field must still fall back.
            for (const payload of [{}, null, { pull_request: null }]) {
                expect(planForEvent('pull_request', payload, checkout)).toEqual(wrongHead)
            }
            expect(wrongHead.jobs).toEqual([...JOBS])
            expect(wrongHead.reason).toBe('The event diff could not be verified')
            for (const plan of [
                planForEvent('push', { before: '0'.repeat(40) }, checkout),
                planForEvent('push', { before: actualBase.toUpperCase() }, checkout),
                planForEvent('push', { before: actualBase }, { cwd, sha: originalBase }),
                planForEvent('push', { before: actualBase }, { cwd, sha: undefined }),
            ]) {
                expect(plan.jobs).toEqual(JOBS.filter(job => job !== 'dependency-review'))
                expect(plan.base).toBe('')
                expect(plan.reason).toBe('The event diff could not be verified')
            }
        })
    })

    test("inherited Git variables don't redirect the planner to another repository", () => {
        withRepository((git, cwd) => {
            writeFileSync(join(cwd, 'README.md'), 'readme\n')
            git('add', '.')
            git('commit', '-m', 'Base')
            const base = git('rev-parse', 'HEAD')
            writeFileSync(join(cwd, 'README.md'), 'changed\n')
            git('commit', '-am', 'Change the README')
            const saved = process.env['GIT_DIR']
            process.env['GIT_DIR'] = join(cwd, 'missing.git')
            try {
                const plan = planForEvent('push', { before: base }, { cwd, sha: git('rev-parse', 'HEAD') })
                expect(plan.jobs).toEqual(['translations', 'static'])
            } finally {
                if (saved === undefined) delete process.env['GIT_DIR']
                else process.env['GIT_DIR'] = saved
            }
        })
    })

    test('a changed path that is not UTF-8 runs everything', () => {
        withRepository((git, cwd) => {
            mkdirSync(join(cwd, 'docs'))
            writeFileSync(join(cwd, 'docs/a.md'), 'a\n')
            git('add', '.')
            git('commit', '-m', 'Base')
            const base = git('rev-parse', 'HEAD')
            // docs/\xff.md would look like documentation if the byte were replaced. Some file
            // systems refuse that name, so the commit is built from Git objects directly.
            const blob = git('hash-object', '-w', '--stdin', Buffer.from('b\n'))
            const docs = git('rev-parse', 'HEAD:docs')
            const listing = Buffer.concat([
                Buffer.from(`${git('ls-tree', docs)}\n100644 blob ${blob}\t`),
                Buffer.from([0xff]),
                Buffer.from('.md\n'),
            ])
            const newDocs = git('mktree', listing)
            const root = git('mktree', Buffer.from(`040000 tree ${newDocs}\tdocs\n`))
            const commit = git('commit-tree', root, '-p', base, '-m', 'Add a file')
            git('update-ref', 'HEAD', commit)
            const plan = planForEvent('push', { before: base }, { cwd, sha: commit })
            expect(plan.reason).toBe('The event diff could not be verified')
            expect(plan.jobs).toEqual(JOBS.filter(job => job !== 'dependency-review'))
        })
    })

    test('a folder that is not a repository runs everything', () => {
        const cwd = mkdtempSync(join(tmpdir(), 'lexmit-app-ci-plan-'))
        try {
            const plan = planForEvent('push', { before: '0'.repeat(40) }, { cwd, sha: '0'.repeat(40) })
            expect(plan.reason).toBe('The event diff could not be verified')
        } finally {
            rmSync(cwd, { recursive: true, force: true })
        }
    })
})

describe('summaryRows', () => {
    type Needs = Record<string, { result: string; outputs?: { plan: string } }>
    const needsFor = (plan: Plan, output = JSON.stringify(plan)): Needs => ({
        ...Object.fromEntries(JOBS.map(job => [job, { result: plan.jobs.includes(job) ? 'success' : 'skipped' }])),
        plan: { result: 'success', outputs: { plan: output } },
    })
    const allMatch = (needs: Needs): boolean => summaryRows(needs).every(([, expected, result]) => expected === result)

    test('only planned skips are accepted', () => {
        const needs = needsFor(planForPaths(['.changes/fix.md'], 'pull_request'))
        expect(allMatch(needs)).toBe(true)
        for (const unexpected of ['failure', 'skipped', 'cancelled']) {
            needs['changelog'] = { result: unexpected }
            expect(summaryRows(needs)).toContainEqual(['changelog', 'success', unexpected])
        }
        needs['plan'] = { result: 'failure' }
        expect(summaryRows(needs)).toEqual([['plan', 'success', 'failure']])
    })

    test('the summary does not wait for Windows or macOS', () => {
        // CI passed doesn't list these jobs in needs, so their results never reach the summary.
        const plan = planForPaths(['crates/desktop/src/main.rs'], 'push')
        expect(plan.windows).toBe(true)
        expect(plan.macos).toBe(true)
        expect(allMatch(needsFor(plan))).toBe(true)
        expect(JOBS).not.toContain('windows')
        expect(JOBS).not.toContain('macos')
    })

    const skipped = planForPaths([], 'push')
    test.each([
        '{"jobs":[]}',
        '{"jobs":["windows"],"windows":false,"macos":false,"base":"","reason":"Changed files"}',
        '{"jobs":["static","static"],"windows":false,"macos":false,"base":"","reason":"Changed files"}',
        '{"jobs":[],"windows":false,"base":"","reason":"Changed files"}',
        '{"jobs":"static","windows":false,"macos":false,"base":"","reason":"Changed files"}',
        '[]',
        'null',
    ])('a broken plan output fails CI passed: %s', output => {
        expect(() => summaryRows(needsFor(skipped, output))).toThrow()
    })

    test('a missing job result fails CI passed', () => {
        const needs = needsFor(skipped)
        delete needs['native']
        expect(() => summaryRows(needs)).toThrow('no result for the native job')
        expect(() => summaryRows({})).toThrow('no result for the plan job')
        expect(() => summaryRows(null)).toThrow('no result for the plan job')
    })

    test('parsePlan keeps a valid plan unchanged', () => {
        const plan = planForPaths(['.changes/fix.md', 'crates/a.rs'], 'pull_request')
        expect(parsePlan(JSON.stringify(plan))).toEqual(plan)
    })
})
