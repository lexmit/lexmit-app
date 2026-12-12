import { describe, expect, test } from 'bun:test'

import { MAX_LENGTH, messageLines, messageProblems } from './commit-message.mts'

const passes = (raw: string, commentChar?: string): boolean => messageProblems(raw, commentChar).length === 0

describe('messageProblems', () => {
    test.each([
        'fix(editor): keep the draft when switching projects',
        'feat: add a language list',
        'feat(editor)!: drop the old file format',
        'docs: update translation status',
        'chore(deps): bump serde_json from 1.0.140 to 1.0.145',
        'chore(deps): bump the cargo-minor-patch group across 1 directory with 5 updates',
        'chore(deps): bump rust-toolchain from 1.99.1 to 1.100.1',
        'ci: run the planner with Bun',
        'fix: handle iOS paths',
        'fix: 2 crashes on startup',
        'fix: keep the draft...',
        'fix: support `Lexmit` 0.5.0',
        'refactor: ёлка',
        'feat: 中文提交',
        `feat: ${'a'.repeat(MAX_LENGTH - 6)}`,
    ])('accepts %p', header => {
        expect(messageProblems(`${header}\n`)).toEqual([])
    })

    test.each([
        ['Fix the bug', 'start with a type'],
        ['fix the bug', 'start with a type'],
        ['feat:no space', 'start with a type'],
        ['feature: add a thing', 'feature is not a type'],
        ['Feat: add a thing', 'write the type Feat in lowercase'],
        ['fix: Keep the draft', 'start the subject in lowercase'],
        ['fix: Ёлка', 'start the subject in lowercase'],
        ['fix: KEEP THE DRAFT', 'start the subject in lowercase'],
        ['fix: keep the draft.', 'full stop'],
        ['fix: ', 'ends with white space'],
        ['fix:', 'write a subject'],
        [' fix: keep the draft', 'starts with white space'],
        ['fix: keep the draft ', 'ends with white space'],
        [`feat: ${'a'.repeat(MAX_LENGTH - 5)}`, `more than ${MAX_LENGTH}`],
    ])('rejects %p', (header, problem) => {
        expect(messageProblems(`${header}\n`).join('\n')).toContain(problem)
    })

    test('quoted words are left out of the case check, as they may be names', () => {
        expect(passes('fix: `Lexmit` crash\n')).toBe(true)
        expect(passes('fix: add `API` docs\n')).toBe(true)
        expect(passes('fix: ADD `api` DOCS\n')).toBe(false)
    })

    test('body lines are wrapped at 100 characters unless they hold a link', () => {
        expect(passes(`fix: x\n\n${'b'.repeat(MAX_LENGTH)}\n`)).toBe(true)
        expect(messageProblems(`fix: x\n\n${'b'.repeat(MAX_LENGTH + 1)}\n`)).toEqual([
            `a line is ${MAX_LENGTH + 1} characters long, more than ${MAX_LENGTH}; wrap the one starting "${'b'.repeat(30)}"`,
        ])
        expect(passes(`fix: x\n\nsee https://example.com/${'u'.repeat(MAX_LENGTH)}\n`)).toBe(true)
    })

    test('stray carriage returns at the ends of the body and footer are trimmed', () => {
        expect(passes(`fix: x\n\n\r${'a'.repeat(MAX_LENGTH)}\n`)).toBe(true)
        expect(passes(`fix: x\n\n${'a'.repeat(MAX_LENGTH)}\r\r\nbody\n`)).toBe(true)
        // The footer is trimmed on its own, from its first trailer.
        expect(passes(`fix: x\n\nbody\n\rRefs: ${'a'.repeat(MAX_LENGTH - 6)}\n`)).toBe(false)
        expect(passes(`fix: x\n\nbody\nRefs: #1\n\r${'a'.repeat(MAX_LENGTH)}\n`)).toBe(false)
    })

    test('a Dependabot message passes', () => {
        const body = [
            'Bumps [serde](https://github.com/serde-rs/serde) from 1.0.1 to 1.0.2.',
            '- [Release notes](https://github.com/serde-rs/serde/releases)',
            '',
            '---',
            'updated-dependencies:',
            '- dependency-name: serde',
            '  dependency-version: 1.0.2',
            '  dependency-type: direct:production',
            '  update-type: version-update:semver-patch',
            '...',
            '',
            'Signed-off-by: dependabot[bot] <support@github.com>',
        ].join('\n')
        expect(messageProblems(`chore(deps): bump serde from 1.0.1 to 1.0.2\n\n${body}\n`)).toEqual([])
    })

    test.each([
        "Merge branch 'main' into topic",
        'Merge pull request #12 from someone/topic',
        "Merge tag 'v1.0.0'",
        'Merge remote-tracking branch origin/main',
        'Revert "feat: add a thing"',
        'fixup! feat: add a thing',
        'squash! anything',
        'amend! anything',
        '1.2.3',
        'v1.2.3-rc.1',
        'chore(release): 1.2.3 [skip ci]',
    ])('leaves Git and release messages alone: %p', header => {
        expect(passes(`${header}\n`)).toBe(true)
    })

    test('like commitlint, ignore patterns see the message only trimmed at the end', () => {
        // "Revert" needs a following space to count as a revert, and trailing spaces are trimmed.
        expect(passes('Revert   \n')).toBe(false)
        expect(passes('# a comment\nRevert "x"\n')).toBe(false)
        expect(passes('Update README.md\n\nMerge branch x\n')).toBe(true)
        expect(passes('=1.2.3\n')).toBe(false)
    })

    test('an empty message, or one of only comments, is skipped, as in commitlint', () => {
        // Git refuses an empty message unless told to allow it.
        expect(messageProblems('')).toEqual([])
        expect(messageProblems(' \n')).toEqual([])
        expect(messageProblems('\t\n')).toEqual([])
        // Git refuses this itself when it strips comments, and git commit -m keeps it as written.
        expect(passes('\n# Please enter the commit message\n')).toBe(true)
        expect(passes('#123 fix crash\n')).toBe(true)
        expect(passes('# a\n\n# b\n')).toBe(true)
    })

    test('a breaking header is read with the breaking pattern first', () => {
        expect(passes('feat(api)!: remove get(): Promise<void>\n')).toBe(true)
        expect(passes('fix(core)!: Use foo(): validate\n')).toBe(false)
    })

    test('the parser\'s cleanup decides what the first line is', () => {
        // Only the exact scissors line cuts the message.
        expect(passes('# --- >8 ---\nNot conventional\n')).toBe(false)
        // A blank line left by a comment above the header is the first line.
        expect(passes('# comment\n\nfix: x\n')).toBe(false)
        // A lone carriage return doesn't end a line.
        expect(passes('fix: a\rb\n')).toBe(false)
        // GPG output is left out.
        expect(passes('gpg: info\nfix: x\n')).toBe(true)
    })

    test('release versions follow semver limits', () => {
        expect(passes('9007199254740991.0.0\n')).toBe(true)
        expect(passes('9007199254740992.0.0\n')).toBe(false)
        expect(passes(`1.0.0-${'a'.repeat(251)}\n`)).toBe(false)
    })

    test('a subject whose start case or pascal case comes out empty or as a number fails', () => {
        // ǅ is title case, which es-toolkit's words leave out.
        expect(passes('fix: ǅ\n')).toBe(false)
        expect(passes('fix: ǅ2 update\n')).toBe(false)
        expect(passes('fix: ǅx update\n')).toBe(true)
    })
})

describe('messageLines', () => {
    test('drops comment lines, the scissors section and surrounding line breaks', () => {
        const raw = [
            '',
            'fix: keep the draft',
            '# Please enter the commit message',
            '',
            'Body.',
            '',
            '# ------------------------ >8 ------------------------',
            'diff --git a/x b/x',
            '',
        ].join('\n')
        expect(messageLines(raw)).toEqual(['fix: keep the draft', '', 'Body.', ''])
    })

    test('reads CRLF messages and keeps spaces after the subject', () => {
        expect(messageLines('fix: x \r\n\r\nbody\r\n')).toEqual(['fix: x ', '', 'body'])
    })

    test('uses the comment prefix Git uses', () => {
        expect(messageLines('fix: x\n; comment\n# kept', ';')).toEqual(['fix: x', '# kept'])
        expect(messageLines('fix: x\n// comment\n/ kept', '//')).toEqual(['fix: x', '/ kept'])
        expect(passes(`fix: x\n; ${'c'.repeat(MAX_LENGTH)}\n`, ';')).toBe(true)
        expect(passes(`fix: x\n# ${'c'.repeat(MAX_LENGTH)}\n`, ';')).toBe(false)
    })
})
