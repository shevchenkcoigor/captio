// Types and typed `invoke` wrappers; they must match the Rust commands.
import { invoke } from '@tauri-apps/api/core'

export interface Network {
  id: string
  name: string
}

export const listNetworks = () => invoke<Network[]>('list_networks')
