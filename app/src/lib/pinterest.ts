import type { PinterestStatus } from './api'

/** Whether the secret key may be left empty: the stored one belongs to the App ID it was saved with. */
export function hasStoredSecret(status: PinterestStatus, appId: string): boolean {
  return status.hasSecret && appId.trim() === status.appId
}

export function canConnect(status: PinterestStatus, appId: string, appSecret: string): boolean {
  return appId.trim() !== '' && (appSecret.trim() !== '' || hasStoredSecret(status, appId))
}
