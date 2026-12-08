// @vitest-environment jsdom
import { cleanup, render, screen } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { AccountsPage } from './AccountsPage'

const listNetworks = vi.hoisted(() => vi.fn())
vi.mock('../lib/api', () => ({ listNetworks }))
afterEach(cleanup)

test('lists the networks as not connected', async () => {
  listNetworks.mockResolvedValue([{ id: 'x', name: 'X' }])
  render(<AccountsPage />)
  expect(await screen.findByText('X: не подключён')).toBeDefined()
})

test('shows why the list could not be read', async () => {
  listNetworks.mockRejectedValue('no backend')
  render(<AccountsPage />)
  expect((await screen.findByRole('alert')).textContent).toBe('no backend')
})
