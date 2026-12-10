// @vitest-environment jsdom
import { act, cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, expect, test, vi, type Mock } from 'vitest'
import type { PinterestStatus } from '../lib/api'
import { AccountsPage } from './AccountsPage'

const api = vi.hoisted(() => ({
  listNetworks: vi.fn(),
  pinterestStatus: vi.fn(),
  pinterestCheck: vi.fn(),
  pinterestConnect: vi.fn(),
  pinterestCancelConnect: vi.fn(),
  pinterestDisconnect: vi.fn(),
  pinterestOpenConsole: vi.fn(),
}))
vi.mock('../lib/api', () => api)

const disconnected: PinterestStatus = {
  appId: '',
  callbackUrl: 'http://localhost:8766/callback',
  hasSecret: false,
  connected: false,
  username: null,
}
const saved: PinterestStatus = { ...disconnected, appId: '123', hasSecret: true }
const connected: PinterestStatus = { ...saved, connected: true, username: 'name' }

beforeEach(() => {
  vi.resetAllMocks()
  api.listNetworks.mockResolvedValue([{ id: 'pinterest', name: 'Pinterest' }])
  api.pinterestStatus.mockResolvedValue(disconnected)
  // still in flight, unless a case is about its result
  api.pinterestCheck.mockReturnValue(new Promise(() => {}))
  api.pinterestCancelConnect.mockResolvedValue(undefined)
  api.pinterestOpenConsole.mockResolvedValue(undefined)
})
afterEach(cleanup)

/** Leaves a mocked command pending, as while Pinterest or the browser has not answered. */
function pending(command: Mock) {
  let resolve: (status: PinterestStatus) => void = () => {}
  let reject: (reason: string) => void = () => {}
  command.mockReturnValue(
    new Promise<PinterestStatus>((onResolve, onReject) => {
      resolve = onResolve
      reject = onReject
    }),
  )
  return { resolve, reject }
}

const connectButton = () => screen.findByRole<HTMLButtonElement>('button', { name: 'Подключить Pinterest' })
const appId = () => screen.getByLabelText<HTMLInputElement>('App ID')
const appSecret = () => screen.getByLabelText<HTMLInputElement>('App secret key')

async function startConnect() {
  api.pinterestStatus.mockResolvedValue(saved)
  const user = userEvent.setup()
  const view = render(<AccountsPage />)
  await user.click(await connectButton())
  return { user, view }
}

test('needs the App ID and the secret key, which is typed into a password field', async () => {
  const user = userEvent.setup()
  render(<AccountsPage />)
  const connect = await connectButton()
  expect(connect.disabled).toBe(true)
  await user.type(appId(), '123')
  expect(connect.disabled).toBe(true)
  await user.type(appSecret(), 'secret')
  expect(connect.disabled).toBe(false)
  expect(appSecret().type).toBe('password')
})

test('does not submit by Enter without a secret key', async () => {
  const user = userEvent.setup()
  render(<AccountsPage />)
  await connectButton()
  await user.type(appId(), '123{Enter}')
  expect(api.pinterestConnect).not.toHaveBeenCalled()
})

test('connects with the entered values', async () => {
  api.pinterestConnect.mockResolvedValue(connected)
  const user = userEvent.setup()
  render(<AccountsPage />)
  await connectButton()
  await user.type(appId(), ' 123 ')
  await user.type(appSecret(), ' secret {Enter}')
  expect(await screen.findByText('Pinterest: подключён (@name)')).toBeDefined()
  expect(api.pinterestConnect).toHaveBeenCalledExactlyOnceWith('123', 'secret')
  expect(screen.getByText(/не отзывает доступ в самом Pinterest/)).toBeDefined()
})

test('uses the stored secret key only for its own App ID', async () => {
  api.pinterestStatus.mockResolvedValue(saved)
  const user = userEvent.setup()
  render(<AccountsPage />)
  const connect = await connectButton()
  expect(appId().value).toBe('123')
  expect(connect.disabled).toBe(false)
  expect(screen.getByText(/Ключ уже сохранён/)).toBeDefined()
  await user.type(appId(), '4')
  expect(connect.disabled).toBe(true)
  expect(screen.queryByText(/Ключ уже сохранён/)).toBeNull()
})

test('drops the secret key once sent and reads the status again after a failed login', async () => {
  api.pinterestStatus.mockResolvedValueOnce(disconnected).mockResolvedValue(saved)
  api.pinterestConnect.mockRejectedValue('Вы отклонили доступ на странице Pinterest.')
  const user = userEvent.setup()
  render(<AccountsPage />)
  await connectButton()
  await user.type(appId(), '123')
  await user.type(appSecret(), 'secret{Enter}')
  expect((await screen.findByRole('alert')).textContent).toBe('Вы отклонили доступ на странице Pinterest.')
  expect(appSecret().value).toBe('')
  expect((await connectButton()).disabled).toBe(false)
})

test('waits for the browser and can be cancelled', async () => {
  const login = pending(api.pinterestConnect)
  const { user } = await startConnect()
  expect(api.pinterestConnect).toHaveBeenCalledExactlyOnceWith('123', '')
  expect(screen.getByRole('status').textContent).toBe('Ждём вход в Pinterest в браузере…')

  await user.click(screen.getByRole('button', { name: 'Отменить вход в Pinterest' }))
  expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Отменяем…' }).disabled).toBe(true)
  await act(async () => login.reject('Вход отменён.'))

  expect((await screen.findByRole('alert')).textContent).toBe('Вход отменён.')
  expect(await connectButton()).toBeDefined()
})

test('cancels a pending login when the page goes away', async () => {
  pending(api.pinterestConnect)
  const { view } = await startConnect()
  api.pinterestCancelConnect.mockClear()
  view.unmount()
  expect(api.pinterestCancelConnect).toHaveBeenCalledOnce()
})

test('disconnects', async () => {
  api.pinterestStatus.mockResolvedValue(connected)
  api.pinterestDisconnect.mockResolvedValue(saved)
  const user = userEvent.setup()
  render(<AccountsPage />)
  await user.click(await screen.findByRole('button', { name: 'Отключить Pinterest' }))
  expect(await screen.findByText('Pinterest: не подключён')).toBeDefined()
  expect(appId().value).toBe('123')
})

test('says that access expired and shows Pinterest as not connected', async () => {
  api.pinterestStatus.mockResolvedValueOnce(connected).mockResolvedValue(saved)
  api.pinterestCheck.mockRejectedValue('Доступ к Pinterest истёк, подключите аккаунт снова.')
  render(<AccountsPage />)
  expect((await screen.findByRole('alert')).textContent).toBe('Доступ к Pinterest истёк, подключите аккаунт снова.')
  expect(await screen.findByText('Pinterest: не подключён')).toBeDefined()
})

test('ignores a check that fails after a newer disconnect', async () => {
  api.pinterestStatus.mockResolvedValue(connected)
  const check = pending(api.pinterestCheck)
  api.pinterestDisconnect.mockResolvedValue(saved)
  const user = userEvent.setup()
  render(<AccountsPage />)
  await user.click(await screen.findByRole('button', { name: 'Отключить Pinterest' }))
  await screen.findByText('Pinterest: не подключён')
  await act(async () => check.reject('Доступ к Pinterest истёк'))
  expect(screen.queryByRole('alert')).toBeNull()
})

test('explains the setup, opens the console and copies the redirect URI', async () => {
  const user = userEvent.setup()
  render(<AccountsPage />)
  await user.click(await screen.findByRole('button', { name: 'Открыть developers.pinterest.com' }))
  expect(api.pinterestOpenConsole).toHaveBeenCalledOnce()
  expect(screen.getByText('Нужен бизнес-аккаунт Pinterest.')).toBeDefined()
  expect(screen.getByText(/видны только их автору/)).toBeDefined()
  await user.click(screen.getByRole('button', { name: 'Копировать Redirect URI' }))
  expect(await screen.findByRole('button', { name: 'Скопировано' })).toBeDefined()
  expect(await navigator.clipboard.readText()).toBe(disconnected.callbackUrl)
})
