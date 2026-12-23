// SPDX-License-Identifier: AGPL-3.0-or-later
// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { t } from '../i18n'
import { ConfirmProvider } from '../components/confirm'
import { ToastProvider } from '../components/toast'

const mockApi = vi.hoisted(() => ({
  Sites: vi.fn(() => Promise.resolve([])),
  ListProfiles: vi.fn(() => Promise.resolve([])),
  ListMobileDevices: vi.fn(() => Promise.resolve([{ id: 'd1', name: 'Phone 1', serial: 1, ramMb: 3072, deletedAt: '2026-10-24T08:00:00Z' }])),
  ListTrashedAPKs: vi.fn(() => Promise.resolve([{ package: 'com.demo.game', label: 'Demo Game', versionName: '1.2', deletedAt: '2026-10-24T08:00:00Z' }])),
  ListTrashedAPKAccounts: vi.fn(() => Promise.resolve([{ id: 'acc-1', name: 'Demo #1', package: 'com.demo.game', deletedAt: '2026-10-24T08:00:00Z' }])),
  PurgeAPKAccount: vi.fn(),
}))

vi.mock('../api', async (orig) => ({
  ...(await orig<typeof import('../api')>()),
  onDataChanged: () => () => {},
  Api: mockApi,
}))
const { TrashPage } = await import('./trash-page')

afterEach(() => {
  cleanup()
  vi.clearAllMocks()
})

describe('TrashPage', () => {
  it('counts trashed mobile devices, APK apps, and APK accounts, and removes rows optimistically while purging', async () => {
    let finishPurge!: () => void
    mockApi.PurgeAPKAccount.mockImplementation(() => new Promise<void>((resolve) => { finishPurge = resolve }))

    render(<ConfirmProvider><ToastProvider><TrashPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    expect(await screen.findByText('Phone 1')).toBeTruthy()
    expect(await screen.findByText('Demo Game')).toBeTruthy()
    expect(await screen.findByText('Demo #1')).toBeTruthy()
    expect(screen.getByText(t.trash.total(0, 1, 1, 1))).toBeTruthy()

    const purgeBtns = screen.getAllByRole('button', { name: t.trash.purge })
    fireEvent.click(purgeBtns[2])
    const dialog = await screen.findByRole('dialog')
    fireEvent.click(within(dialog).getByRole('button', { name: t.confirm.purgeApkAccount('Demo #1').confirm }))

    // Row disappears immediately while PurgeAPKAccount is still pending in the background.
    await waitFor(() => expect(screen.queryByText('Demo #1')).toBeNull())
    expect(mockApi.PurgeAPKAccount).toHaveBeenCalledWith('acc-1')

    mockApi.ListTrashedAPKAccounts.mockResolvedValue([])
    finishPurge()
    await waitFor(() => expect(screen.getByText(t.trash.total(0, 1, 1, 0))).toBeTruthy())
  })
})
