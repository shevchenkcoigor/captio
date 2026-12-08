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
  /** Names the stored connection, so that a publish can be tied to the account that was shown. */
  connectionId: string | null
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

export interface XPost {
  id: string
  url: string
}

/**
 * Publishes a public, paid post. `image` is the file in standard base64, without a `data:` prefix.
 * `connectionId` is the one the user confirmed; rejects when the account has changed since.
 */
export const xPublish = (text: string, image: string | null, connectionId: string | null) =>
  invoke<XPost>('x_publish', { text, image, connectionId })

export const xPostHasLink = (text: string) => invoke<boolean>('x_post_has_link', { text })

export const xOpenPost = (id: string) => invoke<void>('x_open_post', { id })
