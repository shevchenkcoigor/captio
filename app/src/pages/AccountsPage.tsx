import { useEffect, useState } from 'react'
import { listNetworks, type Network } from '../lib/api'
import { XAccount } from './XAccount'

export function AccountsPage() {
  const [networks, setNetworks] = useState<Network[]>([])
  const [error, setError] = useState('')

  useEffect(() => {
    listNetworks().then(setNetworks, (reason: unknown) => setError(String(reason)))
  }, [])

  return (
    <>
      <h1 className="text-xl font-semibold">Аккаунты</h1>
      {error && <p role="alert">{error}</p>}
      <ul>
        {networks.map((network) =>
          network.id === 'x' ? (
            <XAccount key={network.id} name={network.name} />
          ) : (
            <li key={network.id}>{network.name}: не подключён</li>
          ),
        )}
      </ul>
    </>
  )
}
