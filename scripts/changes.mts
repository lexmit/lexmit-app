// Checks the release-note entries in .changes/.
//
// Each user-visible change gets one Markdown file there. The release tooling turns the files
// into the next CHANGELOG.md section; this script only validates them, offline. See
// CONTRIBUTING.md, "Release notes". Run it with `bun scripts/changes.mts check`.

import { existsSync, readdirSync, statSync } from 'node:fs'
import { extname, join } from 'node:path'

import { CheckError, ROOT, byCodeUnit, isObject, parseJson, readText, runMain } from './check-support.mts'

export const CHANGES_DIR = '.changes'
export const CO_AUTHORS_FILE = `${CHANGES_DIR}/co-authors.json`

// Keep a Changelog headings, in the order release notes print them.
export const CATEGORIES = ['added', 'changed', 'deprecated', 'removed', 'fixed', 'security'] as const
export type Category = (typeof CATEGORIES)[number]
const HEADER_KEYS = ['category', 'prs', 'thanks'] as const
type HeaderKey = (typeof HEADER_KEYS)[number]

// Maintainers take part in nearly every change, so release notes credit only other people.
// An entry may not thank a maintainer either.
export const MAINTAINERS = ['ShulhaOleh']

export interface Change {
    file: string
    category: Category
    text: string
    prs: number[]
    thanks: string[]
}

export interface CoAuthors {
    people: Set<string>
    bots: Set<string>
}

// GitHub's rules, as Lexmit applies them: no leading, trailing or doubled hyphen.
const GITHUB_LOGIN = /^[A-Za-z0-9](?:[A-Za-z0-9]|-(?=[A-Za-z0-9])){0,38}$/
const FILE_NAME = /^[a-z0-9]+(?:-[a-z0-9]+)*\.md$/
// Header values are trimmed of spaces and tabs only, so invisible characters are never ignored.
const trimLine = (text: string): string => text.replace(/^[ \t]+|[ \t]+$/g, '')
// Text is trimmed of JavaScript's \s, plus next line (U+0085) and the four information
// separators (U+001C to U+001F), which \s leaves out.
const trimText = (text: string): string => text.replace(/^[\s\u0085\u001c-\u001f]+|[\s\u0085\u001c-\u001f]+$/gu, '')

const isOneOf = <T extends string>(values: readonly T[], value: string | undefined): value is T =>
    (values as readonly (string | undefined)[]).includes(value)

function parseList(file: string, key: HeaderKey, value: string | undefined): string[] {
    if (value === undefined) return []
    const match = /^\[([^\n]*)\]$/.exec(value)
    if (!match) throw new CheckError(`${file}: ${key} must be a list like [a, b]`)
    const items = (match[1] ?? '').split(',').map(trimLine)
    if (items.some(item => !trimText(item))) throw new CheckError(`${file}: ${key} has an empty item`)
    // Other white space, such as a no-break space, would hide what the item really is.
    if (items.some(item => item !== trimText(item))) {
        throw new CheckError(`${file}: ${key} has an item that starts or ends with invisible white space`)
    }
    return items
}

const escapeRegExp = (text: string): string => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')

/** Parses one entry: key: value lines between --- lines, then one paragraph of text. */
export function parseChange(file: string, source: string): Change {
    const match = /^---\n(.*?)\n---\n(.*)$/s.exec(source.replace(/\r\n?/g, '\n'))
    if (!match) throw new CheckError(`${file}: expected a header between two --- lines, then the text`)
    const [, header = '', body = ''] = match
    const fields = new Map<HeaderKey, string>()
    for (const line of header.split('\n')) {
        const pair = /^([A-Za-z0-9_]+):([^\n]*)$/.exec(line)
        if (!pair) throw new CheckError(`${file}: header line ${JSON.stringify(line)} is not key: value`)
        const [, key = '', value = ''] = pair
        if (!isOneOf(HEADER_KEYS, key)) {
            throw new CheckError(`${file}: unknown header key ${key}, expected ${HEADER_KEYS.join(', ')}`)
        }
        if (fields.has(key)) throw new CheckError(`${file}: header key ${key} appears twice`)
        fields.set(key, trimLine(value))
    }

    const category = fields.get('category')
    if (!isOneOf(CATEGORIES, category)) {
        throw new CheckError(`${file}: category must be one of ${CATEGORIES.join(', ')}`)
    }
    const text = trimText(body)
    if (!text) throw new CheckError(`${file}: the entry text is empty`)
    if (/\n[\s\u0085]*\n/u.test(text)) throw new CheckError(`${file}: the entry text must be one paragraph`)
    if (/^[-*+]\s/.test(text)) {
        throw new CheckError(`${file}: write the entry without a list marker, the notes add it`)
    }

    const prs = parseList(file, 'prs', fields.get('prs')).map(item => {
        const number = Number(item)
        if (!/^[1-9][0-9]*$/.test(item) || !Number.isSafeInteger(number)) {
            throw new CheckError(`${file}: ${item} in prs is not a PR number`)
        }
        return number
    })
    const thanks = parseList(file, 'thanks', fields.get('thanks'))
    for (const name of thanks) {
        if (name.startsWith('@') && !GITHUB_LOGIN.test(name.slice(1))) {
            throw new CheckError(`${file}: ${name} in thanks is not a GitHub login`)
        }
    }
    // Maintainers are left out everywhere: in thanks, with or without @, and in the text.
    for (const login of MAINTAINERS) {
        const mention = new RegExp(`(?<![\\p{L}\\p{N}_-])@?${escapeRegExp(login)}(?![\\p{L}\\p{N}_-])`, 'iu')
        if (thanks.some(name => mention.test(name)) || mention.test(text)) {
            throw new CheckError(`${file}: ${login} is a maintainer, and release notes leave maintainers out`)
        }
    }
    return { file, category, text: text.replace(/[\s\u0085]*\n[\s\u0085]*/gu, ' '), prs, thanks }
}

/** Reads every entry, reporting all problems at once. */
export function readChanges(root: string): Change[] {
    const changes: Change[] = []
    const errors: string[] = []
    for (const name of readdirSync(join(root, CHANGES_DIR)).sort(byCodeUnit)) {
        if (name === 'co-authors.json') continue
        const file = `${CHANGES_DIR}/${name}`
        if (extname(name) !== '.md' || !statSync(join(root, file)).isFile()) {
            errors.push(`${file}: only .md entries and co-authors.json belong in ${CHANGES_DIR}/`)
            continue
        }
        if (!FILE_NAME.test(name)) errors.push(`${file}: name the file in lowercase words separated by hyphens`)
        try {
            changes.push(parseChange(file, readText(root, file)))
        } catch (error) {
            if (!(error instanceof CheckError)) throw error
            errors.push(error.message.startsWith(file) ? error.message : `${file}: ${error.message}`)
        }
    }
    if (errors.length) throw new CheckError(errors.join('\n'))
    return changes
}

/** The record of which co-author emails with no GitHub account are people and which are bots. */
export function parseCoAuthors(source: string): CoAuthors {
    const value = parseJson(CO_AUTHORS_FILE, source)
    if (!isObject(value) || Object.keys(value).sort(byCodeUnit).join() !== 'bots,people') {
        throw new CheckError(`${CO_AUTHORS_FILE} must hold exactly the keys people and bots`)
    }
    const emailSet = (key: keyof CoAuthors): Set<string> => {
        const emails = value[key]
        if (!Array.isArray(emails)) throw new CheckError(`${CO_AUTHORS_FILE}: ${key} must be a list`)
        const seen = new Set<string>()
        for (const email of emails) {
            if (typeof email !== 'string' || email !== email.toLowerCase() || !email.includes('@')) {
                throw new CheckError(`${CO_AUTHORS_FILE}: ${JSON.stringify(email)} in ${key} is not a lowercase email`)
            }
            if (seen.has(email)) throw new CheckError(`${CO_AUTHORS_FILE}: ${email} appears twice`)
            seen.add(email)
        }
        return seen
    }
    const people = emailSet('people')
    const bots = emailSet('bots')
    const both = [...people].filter(email => bots.has(email)).sort(byCodeUnit)
    if (both.length) throw new CheckError(`${CO_AUTHORS_FILE} lists ${both.join(', ')} as both`)
    return { people, bots }
}

export function check(root: string = ROOT): Change[] {
    const record = join(root, CO_AUTHORS_FILE)
    if (!existsSync(record) || !statSync(record).isFile()) {
        throw new CheckError(`${CO_AUTHORS_FILE} is missing. It lists who may be credited, and may be empty.`)
    }
    const changes = readChanges(root)
    parseCoAuthors(readText(root, CO_AUTHORS_FILE))
    // A branch could still add an Unreleased section by hand, which the release tooling never reads.
    if (/^## Unreleased[ \t]*$/m.test(readText(root, 'CHANGELOG.md').replace(/\r\n?/g, '\n'))) {
        throw new CheckError(
            `CHANGELOG.md has an Unreleased section. Write each entry as a file in ${CHANGES_DIR}/ instead.`
        )
    }
    return changes
}

runMain(import.meta, {
    usage: 'bun scripts/changes.mts check',
    acceptsArgs: args => args.length === 1 && args[0] === 'check',
    failure: 'Change check failed:',
    run: () => `Change files OK (${check().length} unreleased).`,
})
