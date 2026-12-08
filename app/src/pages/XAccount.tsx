import { useEffect, useEffectEvent, useRef, useState } from 'react'
import { xCancelConnect, xCheck, xConnect, xDisconnect, xOpenConsole, xStatus, type XStatus } from '../lib/api'
import { button } from './styles'

export function XAccount({ name, statusRevision }: { name: string; statusRevision: number }) {
  const [status, setStatus] = useState<XStatus | null>(null)
  const [clientId, setClientId] = useState('')
  const [pending, setPending] = useState<'connect' | 'disconnect' | null>(null)
  const [cancelling, setCancelling] = useState(false)
  const [copied, setCopied] = useState(false)
  const [error, setError] = useState('')
  const connecting = useRef(false)
  // How many connects and disconnects have started; a check that began before the latest one is out of date.
  const commands = useRef(0)
  const report = (reason: unknown) => setError(String(reason))

  useEffect(() => {
    // A reload mid-login leaves the backend waiting for a browser that this page knows nothing about,
    // so cancel it before the form can be used.
    xCancelConnect()
      .catch(report)
      .then(xStatus)
      .then((loaded) => {
        setStatus(loaded)
        setClientId(loaded.clientId)
        return check()
      }, report)
    return () => {
      if (connecting.current) void xCancelConnect()
    }
  }, [])

  // Publishing can remove access that is no longer valid. Only the status is replaced: the Client ID field may
  // hold what the user is typing. A pending connect or disconnect sets the status itself.
  const reload = useEffectEvent(() => {
    if (!status || pending) return
    const startedAt = commands.current
    xStatus().then((stored) => {
      if (commands.current === startedAt) setStatus(stored)
    }, report)
  })
  useEffect(() => {
    // 0 is the first load, which the effect above does
    if (statusRevision > 0) reload()
  }, [statusRevision])

  /** Finds out whether the stored access still works, while the stored status is already shown. */
  async function check() {
    const startedAt = commands.current
    const isStale = () => commands.current !== startedAt
    try {
      const checked = await xCheck()
      if (!isStale()) setStatus(checked)
    } catch (reason) {
      if (isStale()) return
      report(reason)
      const stored = await xStatus()
      if (!isStale()) setStatus(stored)
    }
  }

  async function run(action: 'connect' | 'disconnect', command: () => Promise<XStatus>) {
    commands.current += 1
    setPending(action)
    setError('')
    try {
      setStatus(await command())
    } catch (reason) {
      report(reason)
      // The failed command may still have changed what is stored.
      await xStatus().then(setStatus, report)
    }
    setPending(null)
  }

  async function connect() {
    connecting.current = true
    setCancelling(false)
    await run('connect', () => xConnect(clientId.trim()))
    connecting.current = false
  }

  /** The login ends when `xConnect` rejects, which can be a while after this: X may be answering it. */
  function cancel() {
    setCancelling(true)
    xCancelConnect().catch((reason: unknown) => {
      setCancelling(false)
      report(reason)
    })
  }

  function copy(text: string) {
    navigator.clipboard.writeText(text).then(
      () => setCopied(true),
      (reason: unknown) => setError(`Не удалось скопировать: ${String(reason)}`),
    )
  }

  let state = ''
  if (status) {
    state = status.connected ? 'подключён' : 'не подключён'
    if (status.connected && status.username) state += ` (@${status.username})`
  }

  return (
    <li>
      <p>{status ? `${name}: ${state}` : name}</p>
      {error && <p role="alert">{error}</p>}
      {status?.connected && (
        <button className={button} disabled={pending !== null} onClick={() => void run('disconnect', xDisconnect)}>
          Отключить
        </button>
      )}
      {status && !status.connected && pending === 'connect' && (
        <div className="flex items-center gap-3">
          <p role="status">Ждём вход в браузере…</p>
          <button className={button} disabled={cancelling} onClick={cancel}>
            {cancelling ? 'Отменяем…' : 'Отменить'}
          </button>
        </div>
      )}
      {status && !status.connected && pending !== 'connect' && (
        <div className="my-2 flex flex-wrap items-start gap-6">
          <form
            onSubmit={(event) => {
              event.preventDefault()
              void connect()
            }}
          >
            <div className="flex items-end gap-2">
              <label className="flex flex-col">
                Client ID
                <input
                  className="w-80 rounded border px-2 py-1"
                  name="clientId"
                  value={clientId}
                  onChange={(event) => setClientId(event.target.value)}
                />
              </label>
              <button className={button} type="submit" disabled={!clientId.trim()}>
                Подключить
              </button>
            </div>
            <p className="mt-1 max-w-md text-sm">
              При подключении имя аккаунта читается один раз: X может взять за это около $0.01.
            </p>
          </form>
          <ol className="list-decimal space-y-1 pl-5">
            <li>
              Создайте приложение:{' '}
              <button className={button} onClick={() => void xOpenConsole().catch(report)}>
                Открыть console.x.com
              </button>
            </li>
            <li>Тип приложения: Native App.</li>
            <li>Права: Read and write.</li>
            <li>
              Callback URL: <code className="select-all">{status.callbackUrl}</code>{' '}
              <button className={button} onClick={() => copy(status.callbackUrl)}>
                {copied ? 'Скопировано' : 'Копировать'}
              </button>
            </li>
            <li>Скопируйте OAuth 2.0 Client ID (не Client Secret) в поле Client ID.</li>
          </ol>
        </div>
      )}
    </li>
  )
}
