// SPDX-License-Identifier: AGPL-3.0-or-later
// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { catalogs } from '../i18n'
import { UpdateDialog } from './update-dialog'

const checkUpdate = vi.fn()
const installUpdate = vi.fn()

vi.mock('../api', () => ({
  Api: {
    CheckUpdate: () => checkUpdate(),
    InstallUpdate: () => installUpdate(),
  },
  onUpdateProgress: () => () => {},
  openExternal: vi.fn(),
}))

afterEach(() => {
  cleanup()
  checkUpdate.mockReset()
  installUpdate.mockReset()
})

describe('UpdateDialog', () => {
  it('lets users check for updates and install directly inside the whats-new version modal', async () => {
    const en = catalogs.en
    checkUpdate.mockResolvedValue({
      current: '2.0.1',
      latest: '2.0.2',
      available: true,
      ready: false,
      notes: '- Polish Web, Mobile, and APK.',
      date: '2026-12-25',
      auto: true,
      checkedAt: '',
    })
    installUpdate.mockResolvedValue(undefined)

    render(
      <UpdateDialog
        mode="whats-new"
        version="2.0.1"
        notes="- Initial notes"
        lang="en"
        openProfiles={0}
        onClose={vi.fn()}
      />,
    )

    fireEvent.click(screen.getByRole('button', { name: en.update.check }))
    await waitFor(() => expect(checkUpdate).toHaveBeenCalledTimes(1))

    const installBtn = await screen.findByRole('button', { name: en.update.install })
    fireEvent.click(installBtn)
    await waitFor(() => expect(installUpdate).toHaveBeenCalledTimes(1))
  })
})
