import { useState } from 'react'
import { AccountsPage } from './pages/AccountsPage'
import { PublishPage } from './pages/PublishPage'

const pages = [
  { id: 'accounts', title: 'Аккаунты' },
  { id: 'publish', title: 'Публикация' },
] as const

export default function App() {
  const [page, setPage] = useState<(typeof pages)[number]['id']>('accounts')
  // Counts the moments after which the stored accounts may differ from what the accounts page shows.
  const [statusRevision, setStatusRevision] = useState(0)
  const reloadStatus = () => setStatusRevision((revision) => revision + 1)

  function show(next: typeof page) {
    if (next === 'accounts' && page !== 'accounts') reloadStatus()
    setPage(next)
  }

  return (
    <main className="p-6">
      <nav className="mb-4 inline-flex overflow-hidden rounded border">
        {pages.map(({ id, title }) => (
          <button
            key={id}
            className="px-3 py-1 aria-[current=page]:bg-neutral-800 aria-[current=page]:text-white"
            aria-current={page === id ? 'page' : undefined}
            onClick={() => show(id)}
          >
            {title}
          </button>
        ))}
      </nav>
      {/* Both stay mounted: unmounting would cancel a pending login and lose the draft. */}
      <section data-page="accounts" hidden={page !== 'accounts'}>
        <AccountsPage statusRevision={statusRevision} />
      </section>
      <section data-page="publish" hidden={page !== 'publish'}>
        <PublishPage active={page === 'publish'} onPublishFailed={reloadStatus} />
      </section>
    </main>
  )
}
