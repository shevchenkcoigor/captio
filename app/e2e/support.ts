// Shared by every spec file.
import { browser } from '@wdio/globals'

/**
 * Every spec file starts with this. Naming the window stops the service from looking for the active one before each
 * element command: that lookup needs a frontend plugin the app does not load, so each one waited out a 5 s timeout.
 */
export const startFile = () => browser.tauri.switchWindow('main')
