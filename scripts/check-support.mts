// Shared by the repository checks: error reporting, strict file reading and the command entry.

import { readFileSync, realpathSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

export const ROOT = fileURLToPath(new URL('..', import.meta.url))

/** A problem with the checked files, as opposed to a bug in a check. */
export class CheckError extends Error {}

/** Any value JSON.parse can return. */
export type Json = null | boolean | number | string | Json[] | { [key: string]: Json }
export type JsonObject = { [key: string]: Json }

// File system failures that mean a checked file is missing or unreadable.
const FILE_ERRORS = new Set(['ENOENT', 'ENOTDIR', 'EISDIR', 'EACCES', 'EPERM', 'ELOOP'])

const UTF8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true })

/** Reads a repository file as UTF-8 text, rejecting bytes that are not UTF-8. */
export function readText(root: string, path: string): string {
    const bytes = readFileSync(join(root, path))
    try {
        return UTF8.decode(bytes)
    } catch {
        throw new CheckError(`${path} is not valid UTF-8`)
    }
}

export function parseJson(path: string, text: string): Json {
    try {
        return JSON.parse(text) as Json
    } catch (error) {
        if (error instanceof SyntaxError) throw new CheckError(`${path} is not valid JSON: ${error.message}`)
        throw error
    }
}

export const readJson = (root: string, path: string): Json => parseJson(path, readText(root, path))

export const isObject = (value: unknown): value is JsonObject =>
    typeof value === 'object' && value !== null && !Array.isArray(value)

/** Shows a JSON value in a message without trusting its type. */
export const show = (value: unknown): string =>
    typeof value === 'string' ? value : (JSON.stringify(value) ?? String(value))

/** Orders strings by UTF-16 code units, the same on every platform and locale. */
export const byCodeUnit = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0)

const fileErrorCode = (error: unknown): string | undefined =>
    typeof error === 'object' && error !== null && 'code' in error && typeof error.code === 'string'
        ? error.code
        : undefined

/** True when the error means a checked file is missing or unreadable. */
export const isFileError = (error: unknown): error is Error =>
    error instanceof Error && FILE_ERRORS.has(fileErrorCode(error) ?? '')

// For runtimes without import.meta.main. Compares real paths, so a linked script counts.
function isEntry(url: string): boolean {
    const entry = process.argv[1]
    if (entry === undefined) return false
    try {
        return realpathSync(entry) === realpathSync(fileURLToPath(url))
    } catch {
        return false
    }
}

interface Command {
    usage: string
    acceptsArgs: (args: string[]) => boolean
    failure: string
    run: (args: string[]) => string
}

/** Runs a check as a command: exit 0 on success, 1 on a reported problem, 2 on bad usage. */
export function runMain(meta: ImportMeta, { usage, acceptsArgs, failure, run }: Command): void {
    if (!(meta.main ?? isEntry(meta.url))) return
    const args = process.argv.slice(2)
    if (!acceptsArgs(args)) {
        console.error(`Usage: ${usage}`)
        process.exitCode = 2
        return
    }
    try {
        console.log(run(args))
        process.exitCode = 0
    } catch (error) {
        if (!(error instanceof CheckError) && !isFileError(error)) throw error
        console.error(`${failure}\n${error.message}`)
        process.exitCode = 1
    }
}
