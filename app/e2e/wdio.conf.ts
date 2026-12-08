import { browser } from '@wdio/globals'
import { mkdirSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { appBinary as binary, appEnv } from './environment.ts'
import { startFakePinterest } from './fakePinterest.ts'
import { startFakeX } from './fakeX.ts'

const artifacts = resolve(import.meta.dirname, 'artifacts')
// a constant of its own: WebdriverIO's capability type does not list `tauri:options`
const capability = { browserName: 'tauri', 'tauri:options': { application: binary } }

export const config: WebdriverIO.Config = {
  runner: 'local',
  specs: ['./specs/**/*.e2e.ts'],
  maxInstances: 1,
  // `debug` would print the whole environment of the app, including CI variables
  logLevel: 'info',
  outputDir: join(artifacts, 'logs'),
  services: [
    [
      '@wdio/tauri-service',
      {
        driverProvider: 'embedded',
        appBinaryPath: binary,
        env: appEnv,
        captureBackendLogs: true,
        logDir: join(artifacts, 'logs'),
      },
    ],
  ],
  capabilities: [capability],
  framework: 'mocha',
  mochaOpts: { timeout: 60_000 },
  reporters: ['spec'],
  waitforTimeout: 15_000,
  // a picture of the window at the moment a case failed, uploaded with the other artifacts by CI
  async afterTest(test, _context, { passed, duration }) {
    // per-case time, so a slow case shows in the log (the spec reporter prints only the file total)
    console.log(`[case ${(duration / 1000).toFixed(1)}s] ${test.parent}: ${test.title}`)
    if (passed) return
    const name = `failed-${test.parent}-${test.title}`.replace(/[^\p{L}\p{N}]+/gu, '-').slice(0, 120)
    await browser.saveScreenshot(join(artifacts, 'screenshots', `${name}.png`)).catch(() => undefined)
  },
  // runs in the launcher before the service starts the app, and the servers live as long as the run
  async onPrepare() {
    mkdirSync(join(artifacts, 'screenshots'), { recursive: true })
    const fakeX = await startFakeX()
    fakeX.unref()
    const fakePinterest = await startFakePinterest()
    fakePinterest.unref()
  },
}
