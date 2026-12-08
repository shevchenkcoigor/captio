// @vitest-environment jsdom
import { act, cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, expect, test, vi, type Mock } from 'vitest'
import type { XStatus } from '../lib/api'
import { AccountsPage } from './AccountsPage'

const api = vi.hoisted(() => ({
  listNetworks: vi.fn(),
  xStatus: vi.fn(),
  xCheck: vi.fn(),
  xConnect: vi.fn(),
  xCancelConnect: vi.fn(),
  xDisconnect: vi.fn(),
  xOpenConsole: vi.fn(),
}))
vi.mock('../lib/api', () => api)

const disconnected: XStatus = {
  clientId: 'saved-id',
  callbackUrl: 'http://127.0.0.1:8765/callback',
  connected: false,
  username: null,
  connectionId: null,
}
const connected: XStatus = { ...disconnected, connected: true, username: 'name', connectionId: 'c1' }

beforeEach(() => {
  vi.resetAllMocks()
  api.listNetworks.mockResolvedValue([
    { id: 'x', name: 'X' },
    { id: 'tiktok', name: 'TikTok' },
  ])
  api.xStatus.mockResolvedValue(disconnected)
  // still in flight, unless a case is about its result
  api.xCheck.mockReturnValue(new Promise(() => {}))
  api.xCancelConnect.mockResolvedValue(undefined)
  api.xOpenConsole.mockResolvedValue(undefined)
})
afterEach(cleanup)

/** Leaves a mocked command pending, as while X or the browser has not answered; returns how to settle it. */
function pending(command: Mock) {
  let resolve: (status: XStatus) => void = () => {}
  let reject: (reason: string) => void = () => {}
  command.mockReturnValue(
    new Promise<XStatus>((onResolve, onReject) => {
      resolve = onResolve
      reject = onReject
    }),
  )
  return { resolve, reject }
}

async function startConnect() {
  const user = userEvent.setup()
  const view = render(<AccountsPage />)
  await user.click(await screen.findByRole('button', { name: 'Подключить' }))
  return { user, view }
}

test('lists the networks as not connected, with the saved Client ID', async () => {
  render(<AccountsPage />)
  expect(await screen.findByText('X: не подключён')).toBeDefined()
  expect(screen.getByText('TikTok: не подключён')).toBeDefined()
  expect(screen.getByLabelText<HTMLInputElement>('Client ID').value).toBe('saved-id')
  expect(screen.getByText(/X может взять за это около \$0\.01/)).toBeDefined()
})

test('shows why the list could not be read', async () => {
  api.listNetworks.mockRejectedValue('no backend')
  render(<AccountsPage />)
  expect((await screen.findByRole('alert')).textContent).toBe('no backend')
})

test('shows why the X status could not be read', async () => {
  api.xStatus.mockRejectedValue('Связка ключей недоступна')
  render(<AccountsPage />)
  expect((await screen.findByRole('alert')).textContent).toBe('Связка ключей недоступна')
})

test('cancels a login left over from a reload before reading the status', async () => {
  render(<AccountsPage />)
  await screen.findByText('X: не подключён')
  expect(api.xCancelConnect.mock.invocationCallOrder[0]).toBeLessThan(api.xStatus.mock.invocationCallOrder[0])
})

test('connects with the entered Client ID', async () => {
  api.xConnect.mockResolvedValue(connected)
  const user = userEvent.setup()
  render(<AccountsPage />)
  const input = await screen.findByLabelText('Client ID')
  await user.clear(input)
  await user.type(input, ' new-id {Enter}')
  expect(await screen.findByText('X: подключён (@name)')).toBeDefined()
  expect(api.xConnect).toHaveBeenCalledExactlyOnceWith('new-id')
  expect(screen.queryByLabelText('Client ID')).toBeNull()
})

test('omits the account name when X gave none', async () => {
  api.xStatus.mockResolvedValue({ ...connected, username: null })
  render(<AccountsPage />)
  expect(await screen.findByText('X: подключён')).toBeDefined()
})

test('cannot connect without a Client ID', async () => {
  api.xStatus.mockResolvedValue({ ...disconnected, clientId: '' })
  render(<AccountsPage />)
  const connect = await screen.findByRole<HTMLButtonElement>('button', { name: 'Подключить' })
  expect(connect.disabled).toBe(true)
})

test('shows why the login failed and offers to connect again', async () => {
  api.xConnect.mockRejectedValue('Вход отклонён в X')
  await startConnect()
  expect((await screen.findByRole('alert')).textContent).toBe('Вход отклонён в X')
  expect(await screen.findByRole('button', { name: 'Подключить' })).toBeDefined()
})

test('waits for the browser and can be cancelled', async () => {
  const login = pending(api.xConnect)
  const { user } = await startConnect()
  expect(screen.getByRole('status').textContent).toBe('Ждём вход в браузере…')
  expect(screen.queryByRole('button', { name: 'Подключить' })).toBeNull()

  await user.click(screen.getByRole('button', { name: 'Отменить' }))
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Отменяем…' }).disabled).toBe(true)
  await act(async () => login.reject('Вход отменён'))

  expect((await screen.findByRole('alert')).textContent).toBe('Вход отменён')
  expect(await screen.findByRole('button', { name: 'Подключить' })).toBeDefined()
  expect(api.xConnect).toHaveBeenCalledOnce()
})

test('offers to cancel again when cancelling failed', async () => {
  pending(api.xConnect)
  const { user } = await startConnect()
  api.xCancelConnect.mockRejectedValue('Не удалось отменить')
  await user.click(screen.getByRole('button', { name: 'Отменить' }))
  expect((await screen.findByRole('alert')).textContent).toBe('Не удалось отменить')
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Отменить' }).disabled).toBe(false)
})

test('cancels a pending login when the page goes away', async () => {
  pending(api.xConnect)
  const { view } = await startConnect()
  api.xCancelConnect.mockClear()
  view.unmount()
  expect(api.xCancelConnect).toHaveBeenCalledOnce()
})

test('disconnects', async () => {
  api.xStatus.mockResolvedValue(connected)
  api.xDisconnect.mockResolvedValue(disconnected)
  const user = userEvent.setup()
  render(<AccountsPage />)
  await user.click(await screen.findByRole('button', { name: 'Отключить' }))
  expect(await screen.findByText('X: не подключён')).toBeDefined()
  expect(screen.getByLabelText<HTMLInputElement>('Client ID').value).toBe('saved-id')
})

test('shows why disconnecting failed and what is still stored', async () => {
  api.xStatus.mockResolvedValue(connected)
  api.xDisconnect.mockRejectedValue('Не удалось отключить')
  const user = userEvent.setup()
  render(<AccountsPage />)
  await user.click(await screen.findByRole('button', { name: 'Отключить' }))
  expect((await screen.findByRole('alert')).textContent).toBe('Не удалось отключить')
  expect(screen.getByText('X: подключён (@name)')).toBeDefined()
})

test('opens the console and copies the callback URL', async () => {
  const user = userEvent.setup()
  render(<AccountsPage />)
  await user.click(await screen.findByRole('button', { name: 'Открыть console.x.com' }))
  expect(api.xOpenConsole).toHaveBeenCalledOnce()
  await user.click(screen.getByRole('button', { name: 'Копировать' }))
  expect(await screen.findByRole('button', { name: 'Скопировано' })).toBeDefined()
  expect(await navigator.clipboard.readText()).toBe(disconnected.callbackUrl)
})

test('shows the stored status while checking it, then the checked one', async () => {
  api.xStatus.mockResolvedValue(connected)
  const check = pending(api.xCheck)
  render(<AccountsPage />)
  expect(await screen.findByText('X: подключён (@name)')).toBeDefined()
  await act(async () => check.resolve({ ...connected, username: 'renamed' }))
  expect(screen.getByText('X: подключён (@renamed)')).toBeDefined()
})

test('says that access expired and shows X as not connected', async () => {
  api.xStatus.mockResolvedValueOnce(connected)
  api.xCheck.mockRejectedValue('Доступ к X истёк, подключите аккаунт снова')
  render(<AccountsPage />)
  expect((await screen.findByRole('alert')).textContent).toBe('Доступ к X истёк, подключите аккаунт снова')
  expect(await screen.findByText('X: не подключён')).toBeDefined()
})

test('ignores a check that ends after a newer connect', async () => {
  const check = pending(api.xCheck)
  api.xConnect.mockResolvedValue(connected)
  await startConnect()
  await screen.findByText('X: подключён (@name)')
  await act(async () => check.resolve(disconnected))
  expect(screen.getByText('X: подключён (@name)')).toBeDefined()
})

test('ignores a check that fails after a newer disconnect', async () => {
  api.xStatus.mockResolvedValue(connected)
  const check = pending(api.xCheck)
  api.xDisconnect.mockResolvedValue(disconnected)
  const user = userEvent.setup()
  render(<AccountsPage />)
  await user.click(await screen.findByRole('button', { name: 'Отключить' }))
  await screen.findByText('X: не подключён')
  await act(async () => check.reject('Доступ к X истёк'))
  expect(screen.queryByRole('alert')).toBeNull()
  expect(screen.getByText('X: не подключён')).toBeDefined()
})
