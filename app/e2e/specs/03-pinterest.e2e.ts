import { $, browser, expect } from '@wdio/globals'
import { deniedAppId, expiredAppId } from '../fakePinterest.ts'
import { startFile } from '../support.ts'

// The X form is on the same page, so everything is looked up inside the Pinterest entry.
const entry = 'li[data-network="pinterest"]'
const alert = () => $(`${entry} [role="alert"]`)
const appId = () => $(`${entry} input[name="appId"]`)
const appSecret = () => $(`${entry} input[name="appSecret"]`)
const connectButton = () => $('button=Подключить Pinterest')

async function connectWith(id: string) {
  await appId().setValue(id)
  await appSecret().setValue('e2e-secret')
  await connectButton().click()
}

// The cases run in order and share the app: each starts where the previous one left the Pinterest account.
describe('Pinterest account', () => {
  before(startFile)

  it('needs both the App ID and the secret key', async () => {
    await expect($('p=Pinterest: не подключён')).toBeDisplayed()
    await appId().setValue('e2e-app')
    await expect(connectButton()).toBeDisabled()
    await expect(appSecret()).toHaveAttribute('type', 'password')
  })

  it('shows why Pinterest refused the login', async () => {
    await connectWith(deniedAppId)
    await expect(alert()).toHaveText('Вы отклонили доступ на странице Pinterest.')
    await expect($('p=Pinterest: не подключён')).toBeDisplayed()
    // the secret was stored before the browser opened, and the field does not keep it
    await expect(appSecret()).toHaveValue('')
    await expect(connectButton()).toBeEnabled()
  })

  it('connects a Pinterest account', async () => {
    await connectWith('e2e-app')
    await expect($('p=Pinterest: подключён (@e2e_pinner)')).toBeDisplayed()
    await expect(alert()).not.toExist()
  })

  it('disconnects it and keeps the app', async () => {
    await $('button=Отключить Pinterest').click()
    await expect($('p=Pinterest: не подключён')).toBeDisplayed()
    await expect(appId()).toHaveValue('e2e-app')
    await expect(appSecret()).toHaveValue('')
    await expect(connectButton()).toBeEnabled()
  })

  it('connects again with the stored secret key', async () => {
    await connectButton().click()
    await expect($('p=Pinterest: подключён (@e2e_pinner)')).toBeDisplayed()
    await $('button=Отключить Pinterest').click()
    await expect($('p=Pinterest: не подключён')).toBeDisplayed()
  })

  it('says at start that access expired', async () => {
    await connectWith(expiredAppId)
    await expect($('p=Pinterest: подключён (@e2e_pinner)')).toBeDisplayed()
    await browser.refresh()
    await expect(alert()).toHaveText('Доступ к Pinterest истёк, подключите аккаунт снова.')
    await expect($('p=Pinterest: не подключён')).toBeDisplayed()
  })
})
