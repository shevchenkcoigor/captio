import { expect, test } from 'vitest'
import type { PinterestStatus } from './api'
import { canConnect, hasStoredSecret } from './pinterest'

const status: PinterestStatus = {
  appId: '123',
  callbackUrl: 'http://localhost:8766/callback',
  hasSecret: true,
  connected: false,
  username: null,
}

test('the stored secret serves only the App ID it was saved with', () => {
  expect(hasStoredSecret(status, ' 123 ')).toBe(true)
  expect(hasStoredSecret(status, '1234')).toBe(false)
  expect(hasStoredSecret({ ...status, hasSecret: false }, '123')).toBe(false)
})

test('connecting needs an App ID and a typed or stored secret', () => {
  expect(canConnect(status, '123', '')).toBe(true)
  expect(canConnect(status, '456', '')).toBe(false)
  expect(canConnect(status, '456', '  ')).toBe(false)
  expect(canConnect(status, '456', 'secret')).toBe(true)
  expect(canConnect(status, ' ', 'secret')).toBe(false)
})
