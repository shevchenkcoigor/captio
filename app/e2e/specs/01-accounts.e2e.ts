import { $, browser, expect } from '@wdio/globals'
import { deniedClientId, expiredClientId } from '../fakeX.ts'
import { startFile } from '../support.ts'

// The cases run in order and share the app: each starts where the previous one left the X account.
describe('Accounts', () => {
  before(startFile)

  const connectWith = async (clientId: string) => {
    await $('input[name="clientId"]').setValue(clientId)
    await $('button=Подключить').click()
  }

  it('lists the networks from the Rust side', async () => {
    await expect($('p=X: не подключён')).toBeDisplayed()
    await expect($('li=TikTok: не подключён')).toBeDisplayed()
  })

  it('shows why X refused the login', async () => {
    await connectWith(deniedClientId)
    await expect($('[role="alert"]')).toHaveText('Вы отклонили доступ на странице X.')
    await expect($('p=X: не подключён')).toBeDisplayed()
  })

  it('connects an X account', async () => {
    await connectWith('e2e-client')
    await expect($('p=X: подключён (@e2e_user)')).toBeDisplayed()
    await expect($('[role="alert"]')).not.toExist()
  })

  it('disconnects it and keeps the Client ID', async () => {
    await $('button=Отключить').click()
    await expect($('p=X: не подключён')).toBeDisplayed()
    await expect($('input[name="clientId"]')).toHaveValue('e2e-client')
  })

  it('says at start that access expired', async () => {
    await connectWith(expiredClientId)
    await expect($('p=X: подключён (@e2e_user)')).toBeDisplayed()
    await browser.refresh()
    await expect($('[role="alert"]')).toBeDisplayed()
    await expect($('p=X: не подключён')).toBeDisplayed()
  })
})
