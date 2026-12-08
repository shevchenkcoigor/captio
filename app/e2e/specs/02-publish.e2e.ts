import { $, browser, expect } from '@wdio/globals'
import { expiredClientId, imagePostId, refusalDetail, refusedText, textPostId } from '../fakeX.ts'
import { startFile } from '../support.ts'

/** A 1x1 PNG. */
const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='

const page = '[data-page="publish"]'
const textBox = () => $(`${page} textarea[name="text"]`)
// a text selector cannot be part of a CSS one, so it is looked up inside the page
const publishButton = () => $(page).$('button=Опубликовать')
const confirmation = () => $(`${page} [role="group"]`)

/** The native file dialog cannot be driven, so the file is put into the input from the page. */
async function chooseImage(base64: string) {
  await browser.execute((data) => {
    const bytes = Uint8Array.from(atob(data), (char) => char.charCodeAt(0))
    const transfer = new DataTransfer()
    transfer.items.add(new File([bytes], 'pixel.png', { type: 'image/png' }))
    const input = document.querySelector<HTMLInputElement>('input[name="image"]')!
    input.files = transfer.files
    input.dispatchEvent(new Event('change', { bubbles: true }))
  }, base64)
}

// The cases run in order and share the app.
describe('Publish', () => {
  before(async () => {
    await startFile()
    // whatever was left before, start from a fresh connection with access that does not expire
    await browser.waitUntil(
      async () => (await $('button=Отключить').isExisting()) || (await $('button=Подключить').isExisting()),
    )
    if (await $('button=Отключить').isExisting()) await $('button=Отключить').click()
    await $('input[name="clientId"]').setValue('e2e-client')
    await $('button=Подключить').click()
    await expect($('p=X: подключён (@e2e_user)')).toBeDisplayed()
    await $('button=Публикация').click()
  })

  it('asks before publishing, with the account and the price', async () => {
    await expect(publishButton()).toBeDisabled()
    await textBox().setValue('Привет из Captio')
    await publishButton().click()
    await expect(confirmation()).toHaveText(expect.stringContaining('@e2e_user'))
    await expect(confirmation()).toHaveText(expect.stringContaining('$0.015'))
    await $('button=Не публиковать').click()
    await expect(confirmation()).not.toExist()
    await expect(textBox()).toHaveValue('Привет из Captio')
  })

  it('shows the higher price for a text with a link', async () => {
    await textBox().setValue('Смотрите https://example.com')
    await publishButton().click()
    await expect(confirmation()).toHaveText(expect.stringContaining('$0.20'))
    await $('button=Не публиковать').click()
  })

  it('shows why X refused the post and keeps the draft', async () => {
    await textBox().setValue(refusedText)
    await publishButton().click()
    await $('button=Да, опубликовать').click()
    await expect($(`${page} [role="alert"]`)).toHaveText(expect.stringContaining(refusalDetail))
    await expect(textBox()).toHaveValue(refusedText)
  })

  it('repeats the earlier error when the same draft is to be sent again', async () => {
    await publishButton().click()
    await expect(confirmation()).toHaveText(expect.stringContaining(refusalDetail))
    await $('button=Не публиковать').click()
  })

  it('publishes a text, links to the post and clears the draft', async () => {
    await textBox().setValue('Привет из Captio')
    await publishButton().click()
    await $('button=Да, опубликовать').click()
    await expect($(`${page} code`)).toHaveText(expect.stringContaining(`status/${textPostId}`))
    await expect($('button=Открыть пост')).toBeDisplayed()
    await expect(textBox()).toHaveValue('')
    await expect($(`${page} [role="alert"]`)).not.toExist()
  })

  it('publishes an image', async () => {
    await chooseImage(png)
    await expect($(`${page} img[alt="pixel.png"]`)).toBeDisplayed()
    await publishButton().click()
    await $('button=Да, опубликовать').click()
    await expect($(`${page} code`)).toHaveText(expect.stringContaining(`status/${imagePostId}`))
    await expect($(`${page} img`)).not.toExist()
  })

  it('shows X as not connected after publishing found that access expired', async () => {
    await $('button=Аккаунты').click()
    await $('button=Отключить').click()
    await $('input[name="clientId"]').setValue(expiredClientId)
    await $('button=Подключить').click()
    await expect($('p=X: подключён (@e2e_user)')).toBeDisplayed()
    await $('button=Публикация').click()
    await textBox().setValue('Привет из Captio')
    await publishButton().click()
    await $('button=Да, опубликовать').click()
    await expect($(`${page} [role="alert"]`)).toHaveText('Доступ к X истёк, подключите аккаунт снова.')
    await $('button=Аккаунты').click()
    await expect($('p=X: не подключён')).toBeDisplayed()
  })
})
