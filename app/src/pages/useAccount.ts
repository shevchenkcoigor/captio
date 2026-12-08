import { useEffect, useEffectEvent, useRef, useState } from 'react'

/** The commands of one network. Pass an object that does not change between renders. */
export interface AccountCommands<Status> {
  status: () => Promise<Status>
  /** Rejects when the login is lost. */
  check: () => Promise<Status>
  cancelConnect: () => Promise<void>
  disconnect: () => Promise<Status>
}

/**
 * The state of an account that is connected through a login in the browser. `onLoaded` gets the stored status
 * once, to fill in the form.
 */
export function useAccount<Status>(commands: AccountCommands<Status>, onLoaded: (status: Status) => void) {
  const [status, setStatus] = useState<Status | null>(null)
  const [pending, setPending] = useState<'connect' | 'disconnect' | null>(null)
  const [cancelling, setCancelling] = useState(false)
  const [error, setError] = useState('')
  const connecting = useRef(false)
  // How many connects and disconnects have started; a check that began before the latest one is out of date.
  const started = useRef(0)
  const report = (reason: unknown) => setError(String(reason))

  const load = useEffectEvent(() => {
    // A reload mid-login leaves the backend waiting for a browser that this page knows nothing about,
    // so cancel it before the form can be used.
    commands
      .cancelConnect()
      .catch(report)
      .then(commands.status)
      .then((loaded) => {
        setStatus(loaded)
        onLoaded(loaded)
        return check()
      }, report)
  })

  useEffect(() => {
    load()
    return () => {
      if (connecting.current) void commands.cancelConnect()
    }
  }, [commands])

  /** Finds out whether the stored access still works, while the stored status is already shown. */
  async function check() {
    const startedAt = started.current
    const isStale = () => started.current !== startedAt
    try {
      const checked = await commands.check()
      if (!isStale()) setStatus(checked)
    } catch (reason) {
      if (isStale()) return
      report(reason)
      await commands.status().then((stored) => {
        if (!isStale()) setStatus(stored)
      }, report)
    }
  }

  async function run(action: 'connect' | 'disconnect', command: () => Promise<Status>) {
    started.current += 1
    setPending(action)
    setError('')
    try {
      setStatus(await command())
    } catch (reason) {
      report(reason)
      // The failed command may still have changed what is stored.
      await commands.status().then(setStatus, report)
    }
    setPending(null)
  }

  async function connect(login: () => Promise<Status>) {
    connecting.current = true
    setCancelling(false)
    await run('connect', login)
    connecting.current = false
  }

  /** The login ends when its command rejects, which can be a while after this: the network may be answering. */
  function cancel() {
    setCancelling(true)
    commands.cancelConnect().catch((reason: unknown) => {
      setCancelling(false)
      report(reason)
    })
  }

  const disconnect = () => run('disconnect', commands.disconnect)

  return { status, pending, cancelling, error, report, connect, cancel, disconnect }
}
