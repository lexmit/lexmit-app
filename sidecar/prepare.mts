// Called by sidecar/build.mts: `bun sidecar/prepare.mts <work folder> [archives...]`. Downloads or
// copies every supported Lexmit archive, checks it against engines.json, unpacks it, and writes
// main.mjs, the entry that bun build compiles into one sidecar.

import { createHash } from 'node:crypto'
import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'

import manifest from './engines.json' with { type: 'json' }

const [, , work, ...archives] = process.argv
if (work === undefined) throw new Error('Usage: bun sidecar/prepare.mts <work folder> [archives...]')
const supported = manifest.engines.filter(engine => engine.status === 'supported')
if (archives.length > supported.length) {
    throw new Error('Too many Lexmit archives')
}

async function run(args: string[], cwd?: string): Promise<void> {
    const child = Bun.spawn(args, { ...(cwd === undefined ? {} : { cwd }), stdout: 'inherit', stderr: 'inherit' })
    if ((await child.exited) !== 0) throw new Error(`${args[0]} failed`)
}

for (const [index, { version, package: name, integrity }] of supported.entries()) {
    const directory = join(work, `v${version}`)
    const archive = join(directory, 'lexmit.tgz')
    await mkdir(directory)
    const local = archives[index]
    if (local) {
        await copyFile(local, archive)
    } else {
        await run(['curl', '--fail', '--location', '--silent', '--show-error',
            `https://registry.npmjs.org/${name}/-/lexmit-${version}.tgz`, '-o', archive])
    }
    const digest = createHash('sha512').update(await readFile(archive)).digest('base64')
    if (`sha512-${digest}` !== integrity) {
        throw new Error(`Lexmit ${version} archive failed its integrity check`)
    }
    // A relative name, because GNU tar reads a Windows path such as D:\a as a remote host.
    await run(['tar', '-xzf', 'lexmit.tgz'], directory)
    const pkg: unknown = JSON.parse(await readFile(join(directory, 'package/package.json'), 'utf8'))
    const found = typeof pkg === 'object' && pkg !== null ? (pkg as { name?: unknown; version?: unknown }) : {}
    if (found.name !== name || found.version !== version) {
        throw new Error(`Expected ${name}@${version}, got ${String(found.name)}@${String(found.version)}`)
    }
}

// Emit literal import paths so Bun includes each supported engine in the executable. The entry
// is generated JavaScript because it imports Lexmit's published .mjs files.
const cases = supported.map(({ version }) => {
    const entry = `./v${version}/package/dist/cli.mjs`
    return `    case ${JSON.stringify(version)}:
        await import(${JSON.stringify(entry)})
        break`
}).join('\n')
await writeFile(join(work, 'main.mjs'), `const [version] = process.argv.splice(2, 1)
switch (version) {
${cases}
    default:
        process.stderr.write('Usage: lexmit-sidecar <version> <lexmit arguments>\\n')
        process.exitCode = 2
}
`)
await copyFile(join(work, `v${manifest.catalogVersion}/package/dist/runtime.mjs`),
    join(work, 'runtime.mjs'))
