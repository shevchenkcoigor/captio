import { useEffect, useState } from 'react'
import { listNetworks, type Network } from '../lib/api'
import { XAccount } from './XAccount'

/** A new `statusRevision` makes the page read the stored accounts again. */
export function AccountsPage({ statusRevision = 0 }: { statusRevision?: number }) {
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
            <XAccount key={network.id} name={network.name} statusRevision={statusRevision} />
          ) : (
            <li key={network.id}>{network.name}: не подключён</li>
          ),
        )}
      </ul>
    </>
  )
}
