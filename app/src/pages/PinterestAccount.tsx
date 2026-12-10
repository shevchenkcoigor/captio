import { useState } from 'react'
import {
  pinterestCancelConnect,
  pinterestCheck,
  pinterestConnect,
  pinterestDisconnect,
  pinterestOpenConsole,
  pinterestStatus,
  type PinterestStatus,
} from '../lib/api'
import { canConnect, hasStoredSecret } from '../lib/pinterest'
import { button } from './styles'
import { useAccount, type AccountCommands } from './useAccount'

const input = 'w-80 rounded border px-2 py-1'

const commands: AccountCommands<PinterestStatus> = {
  status: () => pinterestStatus(),
  check: () => pinterestCheck(),
  cancelConnect: () => pinterestCancelConnect(),
  disconnect: () => pinterestDisconnect(),
}

export function PinterestAccount({ name }: { name: string }) {
  const [appId, setAppId] = useState('')
  const [appSecret, setAppSecret] = useState('')
  const [copied, setCopied] = useState(false)
  const [copyError, setCopyError] = useState('')
  const account = useAccount(commands, (loaded) => setAppId(loaded.appId))
  const { status, pending, cancelling } = account
  const error = account.error || copyError

  function connect() {
    const secret = appSecret.trim()
    // The backend keeps the secret; the page drops it as soon as it is sent.
    setAppSecret('')
    setCopyError('')
    void account.connect(() => pinterestConnect(appId.trim(), secret))
  }

  function copy(text: string) {
    navigator.clipboard.writeText(text).then(
      () => {
        setCopied(true)
        setCopyError('')
      },
      (reason: unknown) => setCopyError(`Не удалось скопировать: ${String(reason)}`),
    )
  }

  let state = ''
  if (status) {
    state = status.connected ? 'подключён' : 'не подключён'
    if (status.connected && status.username) state += ` (@${status.username})`
  }

  return (
    <li data-network="pinterest">
      <p>{status ? `${name}: ${state}` : name}</p>
      {error && <p role="alert">{error}</p>}
      {status?.connected && (
        <>
          <button className={button} disabled={pending !== null} onClick={() => void account.disconnect()}>
            Отключить Pinterest
          </button>
          <p className="mt-1 max-w-md text-sm">
            Отключение удаляет токены с этого компьютера, но не отзывает доступ в самом Pinterest.
          </p>
        </>
      )}
      {status && !status.connected && pending === 'connect' && (
        <div className="flex items-center gap-3">
          <p role="status">Ждём вход в Pinterest в браузере…</p>
          <button className={button} disabled={cancelling} onClick={account.cancel}>
            {cancelling ? 'Отменяем…' : 'Отменить вход в Pinterest'}
          </button>
        </div>
      )}
      {status && !status.connected && pending !== 'connect' && (
        <div className="my-2 flex flex-wrap items-start gap-6">
          <form
            className="flex flex-col items-start gap-2"
            onSubmit={(event) => {
              event.preventDefault()
              connect()
            }}
          >
            <label className="flex flex-col">
              App ID
              <input className={input} name="appId" value={appId} onChange={(event) => setAppId(event.target.value)} />
            </label>
            <label className="flex flex-col">
              App secret key
              <input
                className={input}
                name="appSecret"
                type="password"
                autoComplete="off"
                value={appSecret}
                onChange={(event) => setAppSecret(event.target.value)}
              />
            </label>
            {hasStoredSecret(status, appId) && (
              <p className="max-w-80 text-sm">Ключ уже сохранён: оставьте поле пустым, чтобы использовать его.</p>
            )}
            <button className={button} type="submit" disabled={!canConnect(status, appId, appSecret)}>
              Подключить Pinterest
            </button>
          </form>
          <ol className="max-w-xl list-decimal space-y-1 pl-5">
            <li>Нужен бизнес-аккаунт Pinterest.</li>
            <li>
              Создайте приложение и запросите для него доступ Trial:{' '}
              <button className={button} onClick={() => void pinterestOpenConsole().catch(account.report)}>
                Открыть developers.pinterest.com
              </button>
              <p className="text-sm">С доступом Trial будущие пины будут видны только их автору.</p>
            </li>
            <li>
              Добавьте в приложении Redirect URI: <code className="select-all">{status.callbackUrl}</code>{' '}
              <button className={button} onClick={() => copy(status.callbackUrl)}>
                {copied ? 'Скопировано' : 'Копировать Redirect URI'}
              </button>
            </li>
            <li>Скопируйте App ID и App secret key в поля этой формы.</li>
          </ol>
        </div>
      )}
    </li>
  )
}
