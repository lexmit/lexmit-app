// Builds the interface catalogs the desktop app embeds: crates/desktop/build.rs runs
// `bun scripts/catalogs.mts <out>/catalogs.json`. Values are resolved by the catalog engine's
// runtime, the verified copy sidecar/build.mts puts in sidecar/package/dist.

import { readdir, readFile, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'

// Types come from the npm package, which scripts/consistency.mts keeps at the catalog version.
import type * as LexmitRuntime from '@lexmit/lexmit/runtime'

const output = process.argv[2]
if (output === undefined) throw new Error('Usage: bun scripts/catalogs.mts <catalogs.json>')

const runtimeUrl = new URL('../sidecar/package/dist/runtime.mjs', import.meta.url)
const runtime = (await import(runtimeUrl.href)) as typeof LexmitRuntime
const { localeEnglishName, localeNativeName, parseSourceValue, parseTargetValue, resolveTargetValue, usableTargetText } =
    runtime

type Messages = Map<string, string>

const directory = new URL('../locales/', import.meta.url)
const read = async (name: string): Promise<unknown> => JSON.parse(await readFile(new URL(name, directory), 'utf8'))

function flatten(object: unknown, path: string[] = [], result: Messages = new Map()): Messages {
    if (object === null || typeof object !== 'object' || Array.isArray(object)) {
        throw new Error(`Expected a message object at ${path.join('.') || 'catalog root'}`)
    }
    for (const [key, value] of Object.entries(object)) {
        const parts = [...path, key]
        const id = parts.join('.')
        if (typeof value === 'string') {
            if (result.has(id)) throw new Error(`Ambiguous message key: ${id}`)
            result.set(id, value)
        } else {
            flatten(value, parts, result)
        }
    }
    return result
}

const source = flatten(await read('en.json'))
const catalogs: Record<string, Record<string, string>> = { en: Object.fromEntries(source) }
for (const file of (await readdir(directory)).sort()) {
    if (file === 'en.json' || !file.endsWith('.json')) continue
    const targets = flatten(await read(file))
    const entries = Array.from(source, ([key, english]) => {
        const sourceValue = parseSourceValue(english)
        const targetValue = parseTargetValue(targets.get(key))
        const translated = usableTargetText(sourceValue, targetValue) !== undefined
        return { key, text: resolveTargetValue(sourceValue, targetValue), translated }
    })
    // A language nobody has started would only repeat the English, so it stays out of the
    // interface menu until its first translation lands.
    if (!entries.some(entry => entry.translated)) continue
    catalogs[file.slice(0, -5)] = Object.fromEntries(entries.map(({ key, text }) => [key, text]))
}
await writeFile(output, JSON.stringify(catalogs))

// Include native language names for the language list even when the interface itself
// has not been translated into the project's language.
const ids = new Set([...Object.keys(catalogs), 'zh-CN', 'zh-TW'])
const alphabet = 'abcdefghijklmnopqrstuvwxyz'
for (const first of alphabet) {
    for (const second of alphabet) ids.add(first + second)
}
const englishIds = new Set(ids)
const english = new Intl.DisplayNames('en', { type: 'language', fallback: 'none' })
for (const pair of ids) {
    if (pair.length !== 2) continue
    for (const letter of alphabet) {
        if (english.of(pair + letter)) englishIds.add(pair + letter)
    }
}
const nameFiles: [string, Set<string>, (id: string) => string][] = [
    ['language-names.json', ids, localeNativeName],
    ['english-language-names.json', englishIds, localeEnglishName],
]
for (const [file, codes, displayName] of nameFiles) {
    const names = Object.fromEntries(Array.from(codes, id => [id, displayName(id)]).filter(([id, name]) => id !== name))
    await writeFile(join(dirname(output), file), JSON.stringify(names))
}
