// Types and typed `invoke` wrappers; they must match the Rust commands.
import { invoke } from '@tauri-apps/api/core'

export interface Network {
  id: string
  name: string
}

export const listNetworks = () => invoke<Network[]>('list_networks')

export interface PinterestStatus {
  appId: string
  callbackUrl: string
  /** A secret key for `appId` is stored, so `pinterestConnect` may get an empty one. */
  hasSecret: boolean
  connected: boolean
  username: string | null
}

export const pinterestStatus = () => invoke<PinterestStatus>('pinterest_status')

/** Like `pinterestStatus`, but renews the access first; rejects when Pinterest refuses the refresh token. */
export const pinterestCheck = () => invoke<PinterestStatus>('pinterest_check')

/**
 * Resolves only after the login in the browser ends, which can take up to 5 minutes. An empty `appSecret` means
 * the stored one. A typed one is stored just before the browser is opened and stays if the login fails after that;
 * it is not stored when a value is rejected, the App ID cannot be saved or the login is cancelled before then.
 */
export const pinterestConnect = (appId: string, appSecret: string) =>
  invoke<PinterestStatus>('pinterest_connect', { appId, appSecret })

/** Makes a pending `pinterestConnect` reject. Does nothing when no login is pending. */
export const pinterestCancelConnect = () => invoke<void>('pinterest_cancel_connect')

/** Removes the stored tokens; Pinterest is not told. */
export const pinterestDisconnect = () => invoke<PinterestStatus>('pinterest_disconnect')

export const pinterestOpenConsole = () => invoke<void>('pinterest_open_console')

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
