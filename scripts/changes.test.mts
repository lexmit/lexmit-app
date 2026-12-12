import { afterEach, beforeEach, describe, expect, test } from 'bun:test'
import { mkdirSync, mkdtempSync, rmSync, unlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { CheckError } from './check-support.mts'
import { check, parseChange, parseCoAuthors } from './changes.mts'

const entry = (header: string, text = 'Fixed a crash when switching projects.'): string => `---\n${header}\n---\n\n${text}\n`

describe('parseChange', () => {
    test('a full entry', () => {
        const change = parseChange(
            '.changes/fix.md',
            entry(
                'category: fixed\nprs: [12, 15]\nthanks: [@someone, A reporter (Discord)]',
                'Fixed a crash\nwhen switching projects.'
            )
        )
        expect(change.category).toBe('fixed')
        expect(change.prs).toEqual([12, 15])
        expect(change.thanks).toEqual(['@someone', 'A reporter (Discord)'])
        expect(change.text).toBe('Fixed a crash when switching projects.')
    })

    test('CRLF is accepted', () => {
        expect(parseChange('x.md', entry('category: added').replaceAll('\n', '\r\n')).category).toBe('added')
    })

    test.each([
        ['Fixed it.', 'header between two --- lines'],
        [entry('category: improved'), 'category must be one of'],
        [entry('category: fixed\ncategory: added'), 'appears twice'],
        [entry('category: fixed\nauthor: me'), 'unknown header key author'],
        [entry('category: fixed', ''), 'text is empty'],
        [entry('category: fixed', 'One.\n\nTwo.'), 'one paragraph'],
        [entry('category: fixed', '- Fixed it.'), 'without a list marker'],
        [entry('category: fixed\nprs: 12'), 'must be a list'],
        [entry('category: fixed\nprs: [12, ]'), 'empty item'],
        [entry('category: fixed\nprs: [#12]'), 'not a PR number'],
        [entry('category: fixed\nprs: [1٢]'), 'not a PR number'],
        [entry('category: fixed\nprs: [9007199254740993]'), 'not a PR number'],
        [entry('category: \uFEFFadded'), 'category must be one of'],
        [entry('category: added\u2028'), 'category must be one of'],
        [entry('category: fixed', '\u0085'), 'text is empty'],
        [entry('category: fixed', 'One.\r\rTwo.'), 'one paragraph'],
        [entry('category: fixed\nthanks: [@a--b]'), 'not a GitHub login'],
        [entry('category: fixed\nthanks: [@ab-]'), 'not a GitHub login'],
        [entry('category: fixed\nthanks: [\u00a0@bad_login]'), 'invisible white space'],
        [entry('category: fixed\nthanks: [someone, \u00a0]'), 'empty item'],
        [entry('category: fixed\nthanks: [\u001c@bad_login]'), 'invisible white space'],
        [entry('category: fixed\nthanks: [someone, \u001f]'), 'empty item'],
        [entry('category: fixed\nthanks: [@bad_login]'), 'not a GitHub login'],
    ])('rejects %#: %p', (source, message) => {
        expect(() => parseChange('x.md', source)).toThrow(CheckError)
        expect(() => parseChange('x.md', source)).toThrow(message)
    })

    test.each(['@ShulhaOleh', '@shulhaoleh', 'ShulhaOleh', 'ShulhaOleh (Discord)'])(
        'never thanks a maintainer: %s',
        login => {
            const source = entry(`category: fixed\nthanks: [${login}]`)
            expect(() => parseChange('x.md', source)).toThrow(CheckError)
            expect(() => parseChange('x.md', source)).toThrow('maintainer')
        }
    )

    test.each(['Fixed the crash reported by @ShulhaOleh.', 'Fixed a crash shulhaoleh found.'])(
        'never mentions a maintainer in the text: %s',
        text => {
            expect(() => parseChange('x.md', entry('category: fixed', text))).toThrow(CheckError)
            expect(() => parseChange('x.md', entry('category: fixed', text))).toThrow('maintainer')
        }
    )

    test('a longer login that contains a maintainer is fine', () => {
        expect(() => parseChange('x.md', entry('category: fixed\nthanks: [@ShulhaOlehFan]'))).not.toThrow()
        expect(() => parseChange('x.md', entry('category: fixed\nthanks: [ÉShulhaOleh]'))).not.toThrow()
    })
})

describe('parseCoAuthors', () => {
    test('a valid record', () => {
        const record = parseCoAuthors('{"people": ["a@example.com"], "bots": ["bot@example.com"]}')
        expect([...record.people]).toEqual(['a@example.com'])
    })

    test.each([
        ['{"people": []}', 'exactly the keys'],
        ['[]', 'exactly the keys'],
        ['{"people": "a@example.com", "bots": []}', 'must be a list'],
        ['{"people": ["A@example.com"], "bots": []}', 'lowercase email'],
        ['{"people": ["a@example.com", "a@example.com"], "bots": []}', 'appears twice'],
        ['{"people": ["a@example.com"], "bots": ["a@example.com"]}', 'as both'],
        ['{"people": [', 'not valid JSON'],
    ])('rejects %p', (source, message) => {
        expect(() => parseCoAuthors(source)).toThrow(CheckError)
        expect(() => parseCoAuthors(source)).toThrow(message)
    })
})

describe('check', () => {
    let root: string
    beforeEach(() => {
        root = mkdtempSync(join(tmpdir(), 'lexmit-app-changes-'))
        mkdirSync(join(root, '.changes'))
        writeFileSync(join(root, '.changes/co-authors.json'), '{"people": [], "bots": []}')
        writeFileSync(join(root, 'CHANGELOG.md'), '# Changelog\n\n## 0.1.0\n')
    })
    afterEach(() => rmSync(root, { recursive: true, force: true }))

    test('the co-author record is required', () => {
        unlinkSync(join(root, '.changes/co-authors.json'))
        expect(() => check(root)).toThrow('co-authors.json is missing')
    })

    test('reads every entry', () => {
        writeFileSync(join(root, '.changes/a-fix.md'), entry('category: fixed'))
        writeFileSync(join(root, '.changes/new-thing.md'), entry('category: added', 'Added a thing.'))
        expect(check(root).map(change => change.file)).toEqual(['.changes/a-fix.md', '.changes/new-thing.md'])
    })

    test('reports every bad file at once', () => {
        writeFileSync(join(root, '.changes/Bad_Name.md'), entry('category: fixed'))
        writeFileSync(join(root, '.changes/notes.txt'), '')
        writeFileSync(join(root, '.changes/empty.md'), entry('category: fixed', ''))
        mkdirSync(join(root, '.changes/folder.md'))
        let message = ''
        try {
            check(root)
        } catch (error) {
            message = error instanceof Error ? error.message : String(error)
        }
        expect(message).toContain('lowercase words')
        expect(message).toContain('.changes/notes.txt: only .md entries')
        expect(message).toContain('.changes/folder.md: only .md entries')
        expect(message).toContain('text is empty')
    })

    test.each(['# Changelog\n\n## Unreleased\n', '# Changelog\r\n\r\n## Unreleased\r\n'])(
        'an Unreleased section fails: %p',
        changelog => {
            writeFileSync(join(root, 'CHANGELOG.md'), changelog)
            expect(() => check(root)).toThrow('Unreleased')
        }
    )

    test('an entry that is not UTF-8 is reported by name', () => {
        writeFileSync(join(root, '.changes/bad-bytes.md'), Buffer.concat([Buffer.from(entry('category: fixed', 'Fixed ')), Buffer.from([0xff])]))
        expect(() => check(root)).toThrow('.changes/bad-bytes.md is not valid UTF-8')
    })

    test('a missing changelog is a file error, not a check error', () => {
        rmSync(join(root, 'CHANGELOG.md'))
        expect(() => check(root)).toThrow(expect.objectContaining({ code: 'ENOENT' }))
    })
})
