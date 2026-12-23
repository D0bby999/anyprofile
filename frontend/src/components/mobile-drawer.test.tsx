// SPDX-License-Identifier: AGPL-3.0-or-later
// @vitest-environment jsdom
import { expect, it, vi } from 'vitest'
import { act, fireEvent, render, waitFor } from '@testing-library/react'
import { Api, service, vm } from '../api'
import { t } from '../i18n'
import { MobileDrawer } from './mobile-drawer'

vi.mock('./confirm', () => ({ useConfirm: () => vi.fn() }))
vi.mock('./toast', () => ({ useToast: () => ({}) }))
vi.mock('../api', async (orig) => ({
  ...(await orig<typeof import('../api')>()),
  Api: { MobilePlayProtectInfo: vi.fn().mockResolvedValue({ status: 'certified', kind: 'temporary', gsfId: '3973010707504829608' }), VerifyMobilePlayProtect: vi.fn() },
}))

it('does not recheck Play Protect when the mobile list reloads the cache', async () => {
  const noop = () => {}
  const onFixPlayProtect = vi.fn()
  const drawer = (id: string, state = 'running', expiresAt = 0) => <MobileDrawer
    row={service.MobileRow.createFrom({ id, name: 'Phone', state, driver: 'vm', withGms: true,
      preset: 'balanced', ramMb: 2048, cpus: 2, tags: [], notes: '', playProtect: { status: 'certified', kind: 'temporary', expiresAt, checkedAt: 100 } })}
    proxies={[]} knownTags={[]} onClose={noop} onStart={noop} onStop={noop} onShow={noop} onView={noop}
    onScreenshot={noop} onRecord={noop} onTop={noop} onBackup={noop} onRestore={noop} onTrash={noop}
    onFixPlayProtect={onFixPlayProtect}
    onInstallAurora={noop} onInstallApps={noop} />
  const ui = render(drawer('one'))
  await waitFor(() => expect(Api.MobilePlayProtectInfo).toHaveBeenCalledTimes(1))
  ui.rerender(drawer('one'))
  expect(Api.MobilePlayProtectInfo).toHaveBeenCalledTimes(1)
  let finish!: (result: vm.PlayProtectInfo) => void
  vi.mocked(Api.VerifyMobilePlayProtect).mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
  const verify = ui.getByText(t.mobile.playProtectVerify).closest('button')!
  await waitFor(() => expect(verify.disabled).toBe(false))
  fireEvent.click(verify)
  expect(Api.VerifyMobilePlayProtect).toHaveBeenCalledWith('one')
  ui.rerender(drawer('two'))
  await waitFor(() => expect(Api.MobilePlayProtectInfo).toHaveBeenLastCalledWith('two'))
  await act(async () => finish(vm.PlayProtectInfo.createFrom({ status: 'uncertified' })))
  expect(ui.queryByText(t.mobile.playProtectUncertified)).toBeNull()
  const chip = ui.getByText(t.mobile.playProtectCertified)
  expect(chip).toBeTruthy()
  expect(chip.classList.contains('ok')).toBe(false)
  expect(ui.getByText(t.mobile.playProtectCopyAndOpen)).toBeTruthy()
  const clearCache = ui.getByText(t.mobile.clearPlayStoreCache).closest('button')!
  expect(clearCache.disabled).toBe(false)
  fireEvent.click(clearCache)
  expect(onFixPlayProtect).toHaveBeenCalledWith('two')
  ui.rerender(drawer('two', 'stopped', 101))
  await waitFor(() => expect(ui.getByText(t.mobile.playProtectExpired)).toBeTruthy())
  expect(ui.queryByText(t.mobile.playProtectCertified)).toBeNull()
  expect(ui.getByText(t.mobile.playProtectVerify).closest('button')?.disabled).toBe(true)
  expect(ui.container.textContent).toContain(t.mobile.playProtectCached)
  expect(Api.MobilePlayProtectInfo).toHaveBeenCalledTimes(2)
  ui.unmount()
})
