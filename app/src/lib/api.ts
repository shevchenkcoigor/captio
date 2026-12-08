// Types and typed `invoke` wrappers; they must match the Rust commands.
import { invoke } from '@tauri-apps/api/core'

export interface Network {
  id: string
  name: string
}

export const listNetworks = () => invoke<Network[]>('list_networks')

export interface XStatus {
  clientId: string
  callbackUrl: string
  connected: boolean
  username: string | null
}

export const xStatus = () => invoke<XStatus>('x_status')

/** Like `xStatus`, but refreshes expired access first; rejects when X refuses the refresh token. */
export const xCheck = () => invoke<XStatus>('x_check')

/** Resolves only after the login in the browser ends, which can take up to 5 minutes. */
export const xConnect = (clientId: string) => invoke<XStatus>('x_connect', { clientId })

/** Makes a pending `xConnect` reject. Does nothing when no login is pending. */
export const xCancelConnect = () => invoke<void>('x_cancel_connect')

export const xDisconnect = () => invoke<XStatus>('x_disconnect')

export const xOpenConsole = () => invoke<void>('x_open_console')
