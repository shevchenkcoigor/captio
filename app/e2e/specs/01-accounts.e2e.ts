import { $, expect } from '@wdio/globals'
import { startFile } from '../support.ts'

describe('Accounts', () => {
  before(startFile)

  it('lists the networks from the Rust side', async () => {
    await expect($('li=X: не подключён')).toBeDisplayed()
    await expect($('li=TikTok: не подключён')).toBeDisplayed()
  })
})
