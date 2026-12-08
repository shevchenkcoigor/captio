// @vitest-environment jsdom
import { act, cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, expect, test, vi } from 'vitest'
import App from './App'
import type { XStatus } from './lib/api'

const api = vi.hoisted(() => ({
  listNetworks: vi.fn(async () => [{ id: 'x', name: 'X' }]),
  xStatus: vi.fn(
    async (): Promise<XStatus> => ({ clientId: 'saved-id', callbackUrl: '', connected: false, username: null, connectionId: null }),
  ),
  xCheck: vi.fn(() => new Promise(() => {})),
  xConnect: vi.fn(() => new Promise(() => {})),
  xCancelConnect: vi.fn(async () => {}),
  xPostHasLink: vi.fn(async () => false),
  xPublish: vi.fn(),
}))
vi.mock('./lib/api', () => api)

afterEach(cleanup)

test('switching pages keeps a pending login and the draft', async () => {
  const user = userEvent.setup()
  render(<App />)
  await user.click(await screen.findByRole('button', { name: 'Подключить' }))
  api.xCancelConnect.mockClear()

  await user.click(screen.getByRole('button', { name: 'Публикация' }))
  await user.type(screen.getByRole('textbox', { name: 'Текст' }), 'черновик')
  await user.click(screen.getByRole('button', { name: 'Аккаунты' }))
  expect(screen.getByRole('status').textContent).toBe('Ждём вход в браузере…')
  expect(screen.queryByRole('textbox', { name: 'Текст' })).toBeNull()
  expect(api.xCancelConnect).not.toHaveBeenCalled()

  await user.click(screen.getByRole('button', { name: 'Публикация' }))
  expect(screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Текст' }).value).toBe('черновик')
})

const connected: XStatus = { clientId: 'saved-id', callbackUrl: '', connected: true, username: 'name', connectionId: 'c1' }
const disconnected: XStatus = { ...connected, connected: false, username: null, connectionId: null }

test('reads the account again when its page is shown, keeping a typed Client ID', async () => {
  const user = userEvent.setup()
  render(<App />)
  const input = await screen.findByLabelText<HTMLInputElement>('Client ID')
  await user.clear(input)
  await user.type(input, 'typed-id')
  api.xStatus.mockClear()

  await user.click(screen.getByRole('button', { name: 'Публикация' }))
  await user.click(screen.getByRole('button', { name: 'Аккаунты' }))
  expect(api.xStatus).toHaveBeenCalledOnce()
  expect(screen.getByLabelText<HTMLInputElement>('Client ID').value).toBe('typed-id')
})

test.each([
  ['after the failure', false],
  ['while still publishing', true],
])('shows access removed by a publish when the accounts page is opened %s', async (_case, early) => {
  let reject: (reason: string) => void = () => {}
  api.xPublish.mockReturnValue(new Promise((_resolve, onReject) => (reject = onReject)))
  api.xStatus.mockResolvedValue(connected)
  const user = userEvent.setup()
  render(<App />)
  await screen.findByText('X: подключён (@name)')
  await user.click(screen.getByRole('button', { name: 'Публикация' }))
  await user.type(screen.getByRole('textbox', { name: 'Текст' }), 'привет')
  await user.click(screen.getByRole('button', { name: 'Опубликовать' }))
  await user.click(await screen.findByRole('button', { name: 'Да, опубликовать' }))
  if (early) await user.click(screen.getByRole('button', { name: 'Аккаунты' }))

  api.xStatus.mockResolvedValue(disconnected)
  await act(async () => reject('Доступ к X истёк, подключите аккаунт снова.'))
  if (!early) await user.click(screen.getByRole('button', { name: 'Аккаунты' }))
  expect(await screen.findByText('X: не подключён')).toBeDefined()
})
