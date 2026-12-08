// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import type { XPost, XStatus } from '../lib/api'
import { PublishPage } from './PublishPage'

const api = vi.hoisted(() => ({
  xStatus: vi.fn(),
  xPublish: vi.fn(),
  xPostHasLink: vi.fn(),
  xOpenPost: vi.fn(),
}))
vi.mock('../lib/api', () => api)

const connected: XStatus = {
  clientId: 'saved-id',
  callbackUrl: 'http://127.0.0.1:8765/callback',
  connected: true,
  username: 'name',
  connectionId: 'c1',
}
const post: XPost = { id: '123', url: 'https://x.com/name/status/123' }

beforeEach(() => {
  vi.resetAllMocks()
  api.xStatus.mockResolvedValue(connected)
  api.xPostHasLink.mockResolvedValue(false)
  api.xPublish.mockResolvedValue(post)
  api.xOpenPost.mockResolvedValue(undefined)
})
afterEach(cleanup)

function setup() {
  // without `applyAccept: false` a file of a wrong type would never reach the page
  const user = userEvent.setup({ applyAccept: false })
  const view = render(<PublishPage active />)
  return { user, view }
}

const textBox = () => screen.getByLabelText<HTMLTextAreaElement>('Текст')
const fileInput = () => screen.getByLabelText<HTMLInputElement>(/^Изображение/)
const publishButton = () => screen.getByRole<HTMLButtonElement>('button', { name: 'Опубликовать' })
const confirmation = () => screen.queryByRole('group', { name: 'Подтверждение публикации' })
const png = (name = 'cat.png') => new File(['png'], name, { type: 'image/png' })

async function confirm(user: ReturnType<typeof userEvent.setup>) {
  await user.click(publishButton())
  await user.click(await screen.findByRole('button', { name: 'Да, опубликовать' }))
}

test('cannot publish without text or an image', async () => {
  const { user } = setup()
  expect(publishButton().disabled).toBe(true)
  await user.type(textBox(), '   ')
  expect(publishButton().disabled).toBe(true)
  await user.type(textBox(), 'привет')
  expect(publishButton().disabled).toBe(false)
})

test('shows the account and the price, and publishes only after confirming', async () => {
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await user.click(publishButton())
  expect(await screen.findByText('Опубликовать в X от имени @name?')).toBeDefined()
  expect(screen.getByText('Пост увидят все. Цена по прайсу X: $0.015.')).toBeDefined()
  expect(textBox().matches(':disabled')).toBe(true)
  expect(fileInput().matches(':disabled')).toBe(true)
  expect(api.xPostHasLink).toHaveBeenCalledExactlyOnceWith('привет')
  expect(api.xPublish).not.toHaveBeenCalled()

  await user.click(screen.getByRole('button', { name: 'Да, опубликовать' }))
  expect(api.xPublish).toHaveBeenCalledExactlyOnceWith('привет', null, 'c1')
})

test('shows the higher price for a text with a link', async () => {
  api.xPostHasLink.mockResolvedValue(true)
  const { user } = setup()
  await user.type(textBox(), 'https://example.com')
  await user.click(publishButton())
  expect(await screen.findByText('Пост увидят все. Цена по прайсу X: $0.20.')).toBeDefined()
})

test('asks without a name when X gave none', async () => {
  api.xStatus.mockResolvedValue({ ...connected, username: null })
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await user.click(publishButton())
  expect(await screen.findByText('Опубликовать в подключённый аккаунт X?')).toBeDefined()
})

test('publishes nothing when the confirmation is declined', async () => {
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await user.click(publishButton())
  await user.click(await screen.findByRole('button', { name: 'Не публиковать' }))
  expect(confirmation()).toBeNull()
  expect(textBox().value).toBe('привет')
  expect(textBox().matches(':disabled')).toBe(false)
  expect(api.xPublish).not.toHaveBeenCalled()
})

test('drops the confirmation, not the draft, when the page is left', async () => {
  const { user, view } = setup()
  await user.type(textBox(), 'привет')
  await user.click(publishButton())
  await screen.findByRole('button', { name: 'Да, опубликовать' })
  view.rerender(<PublishPage active={false} />)
  view.rerender(<PublishPage active />)
  expect(confirmation()).toBeNull()
  expect(textBox().value).toBe('привет')
})

test('does not offer to publish without a connected account', async () => {
  api.xStatus.mockResolvedValue({ ...connected, connected: false, username: null })
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await user.click(publishButton())
  expect((await screen.findByRole('alert')).textContent).toBe(
    'X не подключён. Подключите аккаунт на странице «Аккаунты».',
  )
  expect(confirmation()).toBeNull()
  expect(publishButton().matches(':disabled')).toBe(false)
})

test('shows why the post could not be checked', async () => {
  api.xPostHasLink.mockRejectedValue('Не удалось проверить текст')
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await user.click(publishButton())
  expect((await screen.findByRole('alert')).textContent).toBe('Не удалось проверить текст')
  expect(confirmation()).toBeNull()
  expect(textBox().value).toBe('привет')
})

test('sends an image alone as base64 without a prefix, then clears the draft', async () => {
  const { user } = setup()
  await user.upload(fileInput(), png())
  expect((await screen.findByRole<HTMLImageElement>('img', { name: 'cat.png' })).src).toBe(
    'data:image/png;base64,cG5n',
  )
  await confirm(user)
  expect(api.xPublish).toHaveBeenCalledExactlyOnceWith('', 'cG5n', 'c1')
  expect(await screen.findByText(post.url)).toBeDefined()
  expect(screen.queryByRole('img')).toBeNull()
  expect(fileInput().value).toBe('')
  expect(publishButton().disabled).toBe(true)
})

test('locks the draft while publishing, then links to the post', async () => {
  let resolve: (published: XPost) => void = () => {}
  api.xPublish.mockReturnValue(new Promise<XPost>((onResolve) => (resolve = onResolve)))
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await user.upload(fileInput(), png())
  await screen.findByRole('img')
  await confirm(user)

  expect(screen.getByRole('status').textContent).toBe('Публикуем…')
  expect(confirmation()).toBeNull()
  for (const control of [textBox(), fileInput(), publishButton()]) expect(control.matches(':disabled')).toBe(true)
  expect(screen.getByRole('button', { name: 'Убрать изображение' }).matches(':disabled')).toBe(true)
  await user.click(publishButton())
  expect(confirmation()).toBeNull()

  await act(async () => resolve(post))
  expect(api.xPublish).toHaveBeenCalledOnce()
  expect(textBox().value).toBe('')
  expect(textBox().matches(':disabled')).toBe(false)
  expect(screen.getByRole('status').textContent).toBe('Пост опубликован.')
  await user.click(screen.getByRole('button', { name: 'Открыть пост' }))
  expect(api.xOpenPost).toHaveBeenCalledExactlyOnceWith('123')
})

test('shows why the post could not be opened and keeps its address', async () => {
  api.xOpenPost.mockRejectedValue('Не удалось открыть браузер')
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await confirm(user)
  await user.click(await screen.findByRole('button', { name: 'Открыть пост' }))
  expect((await screen.findByRole('alert')).textContent).toBe('Не удалось открыть браузер')
  expect(screen.getByText(post.url)).toBeDefined()
})

test('keeps the draft and shows why publishing failed', async () => {
  api.xPublish.mockRejectedValue('На счёте X нет средств')
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await user.upload(fileInput(), png())
  await screen.findByRole('img')
  await confirm(user)
  expect((await screen.findByRole('alert')).textContent).toBe('На счёте X нет средств')
  expect(textBox().value).toBe('привет')
  expect(screen.getByRole('img', { name: 'cat.png' })).toBeDefined()
  expect(publishButton().matches(':disabled')).toBe(false)
  expect(screen.queryByRole('button', { name: 'Открыть пост' })).toBeNull()
})

test('removes the chosen image', async () => {
  const { user } = setup()
  await user.upload(fileInput(), png())
  await user.click(await screen.findByRole('button', { name: 'Убрать изображение' }))
  expect(screen.queryByRole('img')).toBeNull()
  expect(publishButton().disabled).toBe(true)
})

test.each([
  ['a wrong type', new File(['<svg/>'], 'logo.svg', { type: 'image/svg+xml' }), 'Подходят только JPG, PNG, WEBP и GIF.'],
  ['over 5 MB', new File([new Uint8Array(5 * 1024 * 1024 + 1)], 'big.png', { type: 'image/png' }), 'Файл больше 5 МБ.'],
])('refuses a file of %s as soon as it is chosen, dropping the previous one', async (_case, file, reason) => {
  const { user } = setup()
  await user.upload(fileInput(), png())
  await screen.findByRole('img')
  await user.upload(fileInput(), file)
  expect(screen.getByRole('alert').textContent).toBe(`${file.name}: ${reason}`)
  await waitFor(() => expect(screen.queryByRole('img')).toBeNull())
  expect(publishButton().disabled).toBe(true)

  await user.upload(fileInput(), png('other.png'))
  expect(await screen.findByRole('img', { name: 'other.png' })).toBeDefined()
  expect(screen.queryByRole('alert')).toBeNull()
})

const unconfirmed = 'X не подтвердил публикацию. Пост, возможно, уже опубликован.'
const repeatWarning = /повторная отправка создаст дубликат/

test('repeats in the next confirmations what earlier attempts at the same draft ended with', async () => {
  api.xPublish.mockRejectedValueOnce(unconfirmed).mockRejectedValueOnce('Нет сети')
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await confirm(user)
  await screen.findByRole('alert')

  await user.click(publishButton())
  await screen.findByRole('button', { name: 'Да, опубликовать' })
  expect(confirmation()?.textContent).toMatch(repeatWarning)
  expect(confirmation()?.textContent).toContain(unconfirmed)
  await user.click(screen.getByRole('button', { name: 'Да, опубликовать' }))
  await screen.findByText('Нет сети')

  await user.click(publishButton())
  await screen.findByRole('button', { name: 'Да, опубликовать' })
  expect(confirmation()?.textContent).toContain(unconfirmed)
  expect(confirmation()?.textContent).toContain('Нет сети')
})

test.each([
  ['the text changes', async (user: ReturnType<typeof userEvent.setup>) => user.type(textBox(), '!')],
  [
    'an image is added',
    async (user: ReturnType<typeof userEvent.setup>) => {
      await user.upload(fileInput(), png())
      await screen.findByRole('img')
    },
  ],
])('drops the warning when %s', async (_case, change) => {
  api.xPublish.mockRejectedValue(unconfirmed)
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await confirm(user)
  await screen.findByRole('alert')
  await change(user)
  await user.click(publishButton())
  await screen.findByRole('button', { name: 'Да, опубликовать' })
  expect(confirmation()?.textContent).not.toMatch(repeatWarning)
})

test('drops the warning after a publish succeeds', async () => {
  api.xPublish.mockRejectedValueOnce(unconfirmed)
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await confirm(user)
  await screen.findByRole('alert')
  await confirm(user)
  await screen.findByText(post.url)

  await user.type(textBox(), 'привет')
  await user.click(publishButton())
  await screen.findByRole('button', { name: 'Да, опубликовать' })
  expect(confirmation()?.textContent).not.toMatch(repeatWarning)
})

test('sends the connection that the confirmation showed, and keeps the draft when it has changed', async () => {
  api.xStatus.mockResolvedValueOnce({ ...connected, connectionId: 'shown' })
  api.xPublish.mockRejectedValue('Аккаунт X изменился')
  const { user } = setup()
  await user.type(textBox(), 'привет')
  await confirm(user)
  expect(api.xPublish).toHaveBeenCalledExactlyOnceWith('привет', null, 'shown')
  expect((await screen.findByRole('alert')).textContent).toBe('Аккаунт X изменился')
  expect(textBox().value).toBe('привет')
})
