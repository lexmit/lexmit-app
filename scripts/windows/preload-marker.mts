// Part of the Windows test. If this file ever runs, Bun loaded a preload it should not
// have: it writes preload-ran.txt into the current folder.
import { appendFileSync } from 'node:fs'

appendFileSync('preload-ran.txt', `A preload ran in ${process.execPath}\n`)
