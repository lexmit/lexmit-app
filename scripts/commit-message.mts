// Checks a commit message against Conventional Commits, with the rules of commitlint's
// @commitlint/config-conventional preset, which Modrex uses: `type(scope)!: subject`.
//
// It follows the versions Modrex locks (@commitlint/* 21.2.x, conventional-commits-parser 7.1.2,
// es-toolkit 1.52.0, semver 7.8.5) step by step, so a message passes here exactly when it passes
// there. Only the comment prefix differs: commitlint reads core.commentChar as written, and this
// takes the prefix Git itself uses, from the hook.
//
// .githooks/commit-msg runs it as `bun scripts/commit-message.mts <message file> [comment prefix]`.
// It imports nothing, so the hook can run the staged copy on its own.

import { readFileSync } from 'node:fs'

export const TYPES = ['build', 'chore', 'ci', 'docs', 'feat', 'fix', 'perf', 'refactor', 'revert', 'style', 'test']
export const MAX_LENGTH = 100

// The preset's header patterns. The breaking one is tried first: it reads `a(b)!: c(): d` with
// the scope b, where the plain one would take `b)!: c(` as the scope.
const BREAKING_HEADER = /^(\w*)(?:\((.*)\))?!: (.*)$/
const HEADER = /^(\w*)(?:\((.*)\))?!?: (.*)$/
const SCISSORS = '------------------------ >8 ------------------------'

// commitlint leaves Git's merge, revert and fixup messages alone, and release commits. It tests
// these on the whole message as Git wrote it, trimmed at the end.
const IGNORED = [
    /^((Merge pull request)|(Merge (.*?) into (.*?)|(Merge branch (.*?)))(?:\r?\n)*$)/m,
    /^(Merge tag (.*?))(?:\r?\n)*$/m,
    /^(R|r)evert (.*)/,
    /^(R|r)eapply (.*)/,
    /^(amend|fixup|squash)!/,
    /^(Merged (.*?)(in|into) (.*)|Merged PR (.*): (.*))/,
    /^Merge remote-tracking branch(\s*)(.*)/,
    /^Automatic merge(.*)/,
    /^Auto-merged (.*?) into (.*)/,
]

// A version as semver.valid() reads one: at most 256 characters, an optional v, x.y.z with no
// part above the largest safe integer, then optional prerelease and build parts.
const NUMBER = '0|[1-9]\\d*'
const PRERELEASE_ID = `(?:\\d*[a-zA-Z-][a-zA-Z0-9-]*|${NUMBER})`
const SEMVER = new RegExp(
    `^v?(${NUMBER})\\.(${NUMBER})\\.(${NUMBER})(?:-(${PRERELEASE_ID}(?:\\.${PRERELEASE_ID})*))?` +
        '(?:\\+([a-zA-Z0-9-]+(?:\\.[a-zA-Z0-9-]+)*))?$'
)

function isVersion(text: string): boolean {
    if (text.length > 256) return false
    const match = SEMVER.exec(text.trim())
    return match !== null && match.slice(1, 4).every(part => Number(part) <= Number.MAX_SAFE_INTEGER)
}

function isRelease(message: string): boolean {
    const version = (message.split('\n')[0] ?? '')
        .replace(/^chore(\([^)]+\))?:/, '')
        .replace(/\[(skip|ci)(-|\s)(ci|skip)\]/i, '')
        .replace(/\((skip|ci)(-|\s)(ci|skip)\)/i, '')
        .trim()
    return isVersion(version)
}

// Removes line breaks, and only line breaks, from both ends.
function trimNewLines(text: string): string {
    const first = text.search(/[^\r\n]/)
    if (first === -1) return ''
    let last = text.length - 1
    while (text[last] === '\r' || text[last] === '\n') last--
    return text.slice(first, last + 1)
}

/**
 * The lines the parser reads: line breaks trimmed from both ends, everything from the exact
 * scissors line on, comment lines and GPG output left out.
 */
export function messageLines(raw: string, commentPrefix = '#'): string[] {
    const lines = trimNewLines(raw).split(/\r?\n/)
    const scissors = lines.indexOf(`${commentPrefix} ${SCISSORS}`)
    return (scissors === -1 ? lines : lines.slice(0, scissors)).filter(
        line => !line.startsWith(commentPrefix) && !/^\s*gpg:/.test(line)
    )
}

// The parser's footer starts at the first `token: value` trailer or BREAKING CHANGE note.
const NOTE = /^(?:\*\s+)?(BREAKING CHANGE|BREAKING-CHANGE):\s*(.*)/i
const FOOTER_TOKEN = /^(?:BREAKING CHANGE|[\w-]+)(?::\s+|\s+(?:#)).+/i

/**
 * The body and footer lines that commitlint measures. The parser joins each part's lines with
 * line feeds, dropping blank lines before the first, trims line breaks from both ends, and
 * commitlint splits the result again, so a stray carriage return can merge into a line break.
 */
function bodyAndFooterLines(lines: string[]): string[] {
    const footerStart = lines.findIndex(line => NOTE.test(line) || FOOTER_TOKEN.test(line))
    const parts = footerStart === -1 ? [lines] : [lines.slice(0, footerStart), lines.slice(footerStart)]
    return parts.flatMap(part => {
        if (part.length === 0) return []
        const joined = part.reduce((text: string, line) => (text ? `${text}\n${line}` : line), '')
        return trimNewLines(joined).split(/\r?\n/)
    })
}

// es-toolkit's words, deburr, startCase and camelCase, which commitlint's case check uses.
// es-toolkit is MIT licensed, Copyright (c) 2024 Viva Republica, Inc.
const BREAK = '[\\p{Z}\\p{P}\\x00-\\x2f\\x3a-\\x40\\x5b-\\x60\\x7b-\\xbf\\xd7\\xf7]'
const MISC = '(?:[\\p{Lm}\\p{Lo}]\\p{M}*)'
const LOWER_CONTRACTION = "(?:['’](?:d|ll|m|re|s|t|ve))?"
const UPPER_CONTRACTION = "(?:['’](?:D|LL|M|RE|S|T|VE))?"
const WORD = new RegExp(
    [
        `\\p{Lu}?\\p{Ll}+${LOWER_CONTRACTION}(?=${BREAK}|\\p{Lu}|$)`,
        `(?:\\p{Lu}|${MISC})+${UPPER_CONTRACTION}(?=${BREAK}|\\p{Lu}(?:\\p{Ll}|${MISC})|$)`,
        `\\p{Lu}?(?:\\p{Ll}|${MISC})+${LOWER_CONTRACTION}`,
        `\\p{Lu}+${UPPER_CONTRACTION}`,
        '\\d*(?:1ST|2ND|3RD|(?![123])\\dTH)(?=\\b|[a-z_])',
        '\\d*(?:1st|2nd|3rd|(?![123])\\dth)(?=\\b|[A-Z_])',
        '\\d+',
        '\\p{Emoji_Presentation}',
        '\\p{Extended_Pictographic}',
    ].join('|'),
    'gu'
)
const DEBURRED = new Map(
    Object.entries({
        Æ: 'Ae', Ð: 'D', Ø: 'O', Þ: 'Th', ß: 'ss', æ: 'ae', ð: 'd', ø: 'o', þ: 'th', Đ: 'D', đ: 'd',
        Ħ: 'H', ħ: 'h', ı: 'i', Ĳ: 'IJ', ĳ: 'ij', ĸ: 'k', Ŀ: 'L', ŀ: 'l', Ł: 'L', ł: 'l', ŉ: "'n",
        Ŋ: 'N', ŋ: 'n', Œ: 'Oe', œ: 'oe', Ŧ: 'T', ŧ: 't', ſ: 's',
    })
)
// Walks UTF-16 code units, as es-toolkit does.
function deburr(text: string): string {
    let result = ''
    for (const char of text.normalize('NFD').split('')) {
        const combining =
            (char >= '̀' && char <= 'ͯ') ||
            (char >= '⃐' && char <= '⃿') ||
            (char >= '︠' && char <= '︯')
        if (!combining) result += DEBURRED.get(char) ?? char
    }
    return result
}
const words = (text: string): string[] => (text.match(WORD) ?? []).filter(word => word !== '')
const caseWords = (text: string): string[] => words(deburr(text).replace(/['’]/g, ''))
const upperFirst = (text: string): string => text.substring(0, 1).toUpperCase() + text.substring(1)
const capitalize = (word: string): string => word.charAt(0).toUpperCase() + word.slice(1).toLowerCase()
const startCase = (text: string): string =>
    words(deburr(text).replace(/['’]/g, '').trim())
        .map(word => (word === word.toUpperCase() ? word : (word[0] ?? '').toUpperCase() + word.slice(1).toLowerCase()))
        .join(' ')
function camelCase(text: string): string {
    const [first, ...rest] = caseWords(text)
    return first === undefined ? '' : first.toLowerCase() + rest.map(capitalize).join('')
}

// commitlint's case check: quoted words, which can be names, are left out, and a conversion
// that comes out empty or starting with a digit counts as a match.
function hasCase(text: string, convert: (input: string) => string): boolean {
    const input = text.replace(/`.*?`|".*?"|'.*?'/g, '').trim()
    const converted = convert(input)
    return converted === '' || /^\d/.test(converted) || converted === input
}

const SUBJECT_CASES: [string, (input: string) => string][] = [
    ['sentence case', upperFirst],
    ['start case', startCase],
    ['pascal case', input => upperFirst(camelCase(input))],
    ['all capitals', input => input.toUpperCase()],
]

/** Every problem with a message as Git wrote it. An empty list means it passes. */
export function messageProblems(raw: string, commentPrefix = '#'): string[] {
    // commitlint's --edit skips an empty message. Git refuses one unless told to allow it.
    if (raw.trim() === '') return []
    const written = raw.trimEnd()
    if (IGNORED.some(pattern => pattern.test(written)) || isRelease(written)) return []

    const [header = '', ...rest] = messageLines(raw, commentPrefix)
    // Nothing left to parse, as with a message of only comment lines: commitlint skips it. Git
    // refuses it when it strips comments, and keeps it as written after git commit -m.
    if (header === '' && rest.length === 0) return []
    const problems: string[] = []
    if (header === '') problems.push('the first line is empty; put the type and subject there')
    if (header !== header.trimStart()) problems.push('the first line starts with white space')
    if (header !== header.trimEnd()) problems.push('the first line ends with white space')
    if (header.length > MAX_LENGTH) {
        problems.push(`the first line is ${header.length} characters long, more than ${MAX_LENGTH}`)
    }

    const [, type = '', , subject = ''] = BREAKING_HEADER.exec(header) ?? HEADER.exec(header) ?? []
    if (type === '') {
        problems.push('start with a type, as in "fix: ..." or "feat(editor): ..."')
    } else {
        if (type.toLowerCase() !== type) problems.push(`write the type ${type} in lowercase`)
        if (!TYPES.includes(type)) problems.push(`${type} is not a type; use one of ${TYPES.join(', ')}`)
    }
    if (subject === '') {
        problems.push('write a subject after the colon and space')
    } else if (/^[\p{Ll}\p{Lu}\p{Lt}]/iu.test(subject)) {
        const matched = SUBJECT_CASES.filter(([, convert]) => hasCase(subject, convert)).map(([name]) => name)
        if (matched.length) problems.push(`start the subject in lowercase; it reads as ${matched.join(', ')}`)
    }
    const colon = header.indexOf(':')
    const endsWithColon = colon > 0 && colon === header.length - 1
    if (!endsWithColon && header.endsWith('.') && !header.endsWith('...')) {
        problems.push('end the first line without a full stop')
    }

    // Lines below the first may be longer when they hold a link, which can't be wrapped.
    for (const line of bodyAndFooterLines(rest)) {
        if (line.length > MAX_LENGTH && !/\bhttps?:\/\/\S+/.test(line)) {
            const start = line.trim().slice(0, 30)
            problems.push(`a line is ${line.length} characters long, more than ${MAX_LENGTH}; wrap the one starting "${start}"`)
        }
    }
    return problems
}

if (import.meta.main) {
    const [file, commentPrefix] = process.argv.slice(2)
    if (file === undefined) {
        console.error('Usage: bun scripts/commit-message.mts <message file> [comment prefix]')
        process.exitCode = 2
    } else {
        const problems = messageProblems(readFileSync(file, 'utf8'), commentPrefix || '#')
        if (problems.length) {
            console.error(
                [
                    'The commit message does not follow Conventional Commits:',
                    ...problems.map(problem => `- ${problem}`),
                    '',
                    'Write it as type(scope): subject, for example',
                    '  fix(editor): keep the draft when switching projects',
                    `Types: ${TYPES.join(', ')}. See CONTRIBUTING.md#pull-request-rules.`,
                    `Git kept the message in ${file}.`,
                ].join('\n')
            )
            process.exitCode = 1
        }
    }
}
