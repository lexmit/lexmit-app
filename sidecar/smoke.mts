// Check the native Git installation, sidecar size and startup of every bundled engine.
import { spawnSync } from 'node:child_process'
import { stat } from 'node:fs/promises'
import { join } from 'node:path'
import manifest from './engines.json' with { type: 'json' }

const bin = join(import.meta.dir, 'bin')
const git = join(bin, { win32: 'git/cmd/git.exe', darwin: 'git/bin/git' }[process.platform as string] ?? 'git')
const version = spawnSync(git, ['--version'], { encoding: 'utf8', timeout: 10000 })
if (version.error) throw version.error
if (version.status !== 0 || !version.stdout.startsWith('git version ')) {
    throw new Error(`Bundled Git failed to start: ${version.stderr}`)
}

const executable = join(bin, process.platform === 'win32' ? 'lexmit-sidecar.exe' : 'lexmit-sidecar')
const size = (await stat(executable)).size / (1024 * 1024)
console.log(`Sidecar size: ${size.toFixed(1)} MiB`)
// Leave room for platform differences and runtime growth while catching an untrimmed JIT build.
if (size > 100) throw new Error('Native sidecar exceeds 100 MiB')

for (const { version, status } of manifest.engines) {
    if (status !== 'supported') continue
    const timings: number[] = []
    for (let attempt = 0; attempt < 5; attempt++) {
        const start = performance.now()
        const child = spawnSync(executable, [version, 'help'], { encoding: 'utf8', timeout: 10000 })
        timings.push(performance.now() - start)
        if (child.error) throw child.error
        if (child.status !== 0 || !child.stdout.includes('lexmit translation CLI')) {
            throw new Error(`Lexmit ${version} help failed (${child.status}): ${child.stderr}`)
        }
    }
    timings.sort((a, b) => a - b)
    const median = timings[2]!
    console.log(`Lexmit ${version} median startup: ${median.toFixed(1)} ms`)
    // Shared runners vary. Catch only severe regressions.
    if (median > 2000) throw new Error(`Lexmit ${version} median startup exceeds 2 seconds`)
}
