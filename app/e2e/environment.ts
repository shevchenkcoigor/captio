// The app's data lives under a new temporary HOME, so a local run touches nothing of the developer's. Nothing
// here removes files: the folder stays in the system temp directory, which the OS cleans.
import { mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fakePinterestUrl } from './fakePinterest.ts'
import { fakeXUrl } from './fakeX.ts'

const home = (process.env.CAPTIO_E2E_HOME ??= mkdtempSync(join(tmpdir(), 'captio-e2e-')))
const executable = process.platform === 'win32' ? 'captio.exe' : 'captio'
// CAPTIO_E2E_BINARY: a copy of the test build, for when another build in the same checkout replaces the original
export const appBinary =
  process.env.CAPTIO_E2E_BINARY ?? join(import.meta.dirname, '../src-tauri/target/debug', executable)

export const appEnv = {
  HOME: home,
  XDG_DATA_HOME: join(home, '.local', 'share'),
  XDG_CONFIG_HOME: join(home, '.config'),
  XDG_CACHE_HOME: join(home, '.cache'),
  CAPTIO_E2E_X_URL: fakeXUrl,
  CAPTIO_E2E_PINTEREST_URL: fakePinterestUrl,
}
