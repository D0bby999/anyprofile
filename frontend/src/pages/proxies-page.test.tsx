// SPDX-License-Identifier: AGPL-3.0-or-later
// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { t } from '../i18n'
import { ConfirmProvider } from '../components/confirm'
import { ToastProvider } from '../components/toast'
import { partnersOf } from '../lib/partners'

const proxy = (id: string, extra = {}) => ({ id, label: `gw.example:${id}`, scheme: 'http', host: 'gw.example', port: 10001, note: '',
  country: 'US', exitIp: '', timezone: '', status: 'unchecked', checkedAt: '', expiresAt: '', rotating: false, usedBy: [], ...extra })
const openExternal = vi.fn()
const addProxy = vi.fn()
const updateProxy = vi.fn().mockResolvedValue(undefined)
const importProxies = vi.fn().mockImplementation(() => Promise.resolve({
  added: 0,
  failed: [{ line: 1, err: 'expected host:port or host:port:user:pass', code: 'format', display: '' }],
  unreachable: ['gw.example:10010'],
}))
vi.mock('../api', async (orig) => ({
  ...(await orig<typeof import('../api')>()),
  openExternal: (u: string) => openExternal(u),
  onDataChanged: () => () => {},
  Api: { ListProxies: () => Promise.resolve([proxy('1', { exitIp: '1.2.3.4', timezone: 'America/New_York', status: 'ok',
      usedBy: ['Kênh A', 'Kênh B', 'Kênh C', 'Kênh D', 'Kênh E'] }), proxy('2'),
    proxy('3', { exitIp: '5.6.7.8', timezone: 'America/New_York', exitIp6: '2001:db8::7', timezone6: 'America/Chicago' }),
    proxy('4', { exitIp: '9.9.9.9', timezone: 'Europe/Paris', checkedAt: '2026-10-24T08:00:00Z', failedAt: '2026-10-24T08:00:00Z' }),
    proxy('5', { checkedAt: '2026-10-24T08:00:00Z', failedAt: '2026-10-24T08:00:00Z' })]),
    AddProxy: (inArg: unknown) => addProxy(inArg),
    UpdateProxy: (id: string, meta: unknown) => updateProxy(id, meta),
    CheckAllProxies: () => Promise.resolve(2),
    ImportProxies: (text: string, exp: string) => importProxies(text, exp) },
}))
const { ProxiesPage } = await import('./proxies-page')

afterEach(() => { cleanup(); addProxy.mockReset(); updateProxy.mockClear(); importProxies.mockClear() })

describe('ProxiesPage', () => {
  it('shows the exit IP with its timezone in one column', async () => {
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    const ip = await screen.findByText('1.2.3.4')
    expect(ip.closest('td')?.textContent).toContain('America/New_York')
    expect(screen.getByRole('columnheader', { name: t.proxies.colExit })).toBeTruthy()
    expect(screen.getAllByRole('columnheader')).toHaveLength(6)
    expect(screen.getAllByText(t.proxies.unchecked).length).toBeGreaterThan(0)
  })

  it('names one profile using a proxy and counts the rest', async () => {
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    const row = (await screen.findByText('1.2.3.4')).closest('tr')!
    expect(within(row).getByText('Kênh A')).toBeTruthy()
    expect(within(row).queryByText('Kênh B')).toBeNull()
    const more = within(row).getByText('+4')
    expect(more.getAttribute('title')).toContain('Kênh E')
  })

  it('marks a proxy whose last check failed, and says how many failed after Check all', async () => {
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    const ip = await screen.findByText('9.9.9.9')
    expect(within(ip.closest('tr')!).getByText(t.proxies.failed)).toBeTruthy()
    expect(within(ip.closest('tr')!).queryByText(t.proxies.ok)).toBeNull()
    const never = screen.getByText('gw.example:5').closest('tr')!
    expect(within(never).getByText(t.proxies.failed)).toBeTruthy()
    expect(within(never).queryByText(t.proxies.unchecked)).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: t.proxies.checkAll }))
    expect(await screen.findByText(t.proxies.failedCount(2))).toBeTruthy()
  })

  it('puts a pasted line that is not a proxy and an unreachable proxy in words', async () => {
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    await screen.findByText('1.2.3.4')
    fireEvent.change(screen.getByRole('textbox', { name: t.proxies.addTitle }), { target: { value: 'proxy cua toi' } })
    fireEvent.click(screen.getByRole('button', { name: t.proxies.import }))
    expect(await screen.findByText(t.proxies.failedLine(1, t.proxies.parseErr.format))).toBeTruthy()
    expect(await screen.findByText(`gw.example:10010: ${t.errors.proxy_unreachable}`)).toBeTruthy()
  })

  it('warns when sites with IPv6 see the proxy in another timezone', async () => {
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    const warn = await screen.findByTitle(t.proxies.ipv6Elsewhere('2001:db8::7', 'America/Chicago'))
    expect(warn.closest('td')?.textContent).toContain('5.6.7.8')
    expect(screen.getAllByTitle(/IPv6/)).toHaveLength(1)
  })

  it.each([
    ['IPRoyal', 'https://iproyal.sjv.io/X4aYqG'],
    ['MarsProxies', 'https://marsproxies.sjv.io/bkJz7g'],
    ['Proxy-Cheap', 'https://app.proxy-cheap.com/r/NZNb2Ik0'],
    ['Webshare', 'https://www.webshare.io/?referral_code=e18t5gbij3d3'],
    ['Rapidproxy', 'https://www.rapidproxy.io/?code=GN72DW2EP'],
    ['LumiProxy', 'https://www.lumiproxy.com/?invite_code=97EJLV'],
    ['Bright Data', 'https://get.brightdata.com/nhyeetzbk27n'],
    ['Decodo', 'https://dashboard.decodo.com/register?referral_code=2973fec4bd68c176365c5cf1ef80bade6eaccdde'],
    ['Oxylabs', 'https://oxylabs.go2cloud.org/aff_c?offer_id=7&aff_id=2794'],
    ['Oxylabs China', 'https://oxylabs.go2cloud.org/aff_c?offer_id=17&aff_id=2794'],
    ['DataImpulse', 'https://dataimpulse.com/?aff=e68ede41-33fe-4532-ab36-2240e6a1142d'],
    ['Rayobyte', 'https://rayobyte.com/products/residential-proxies/?ref=chau-d11bd8'],
  ])('lists every provider under Buy proxies and opens %s in the browser', async (provider, url) => {
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    await screen.findByText('1.2.3.4')
    fireEvent.click(screen.getByRole('button', { name: t.proxies.buy }))
    const dialog = screen.getByRole('dialog', { name: t.proxies.buy })
    const items = within(dialog).getAllByRole('listitem')
    expect(items.map((item) => item.querySelector('b')?.textContent))
      .toEqual(partnersOf('proxy').map((p) => p.name))
    expect(items[0].textContent).toContain(t.partners.recommended)
    expect(items[1].textContent).toContain(t.partners.recommended)
    expect(within(dialog).queryByText('PostClaw')).toBeNull()
    const btn = items.find((item) => item.querySelector('b')?.textContent === provider)!.querySelector('button')!
    fireEvent.click(btn)
    expect(openExternal).toHaveBeenCalledWith(url)
  })

  it('keeps recommendation order when filtering Buy proxies and restores every provider with All', async () => {
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    await screen.findByText('1.2.3.4')
    fireEvent.click(screen.getByRole('button', { name: t.proxies.buy }))
    const dialog = screen.getByRole('dialog', { name: t.proxies.buy })
    fireEvent.click(within(within(dialog).getByRole('group', { name: t.partners.filter })).getByRole('button', { name: t.partners.types.mobile }))
    const mobile = partnersOf('proxy').filter((p) => p.types?.includes('mobile'))
    expect(within(dialog).getAllByRole('listitem').map((item) => item.querySelector('b')?.textContent))
      .toEqual(mobile.map((p) => p.name))
    expect(within(dialog).queryByText('Massive')).toBeNull()
    fireEvent.click(within(dialog).getByRole('button', { name: t.partners.all }))
    expect(within(dialog).getAllByRole('listitem').map((item) => item.querySelector('b')?.textContent))
      .toEqual(partnersOf('proxy').map((p) => p.name))
  })

  it('adds a single https proxy through the Add proxy modal and shows check failures or inline errors', async () => {
    addProxy
      .mockRejectedValueOnce('anyprofile:proxy_host: bad host')
      .mockResolvedValueOnce({ proxy: proxy('6', { label: 'TLS Gate', scheme: 'https', host: 'tls.example', port: 443 }), checkErr: '' })

    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    await screen.findByText('1.2.3.4')

    fireEvent.click(screen.getByRole('button', { name: t.proxies.newBtn }))
    const dialog = screen.getByRole('dialog', { name: t.proxies.newTitle })
    const schemeSelect = within(dialog).getByLabelText(t.proxies.scheme) as HTMLSelectElement
    expect([...schemeSelect.options].map((o) => o.value)).toEqual(['http', 'https', 'socks5'])

    fireEvent.change(within(dialog).getByLabelText(t.proxies.label), { target: { value: 'TLS Gate' } })
    fireEvent.change(schemeSelect, { target: { value: 'https' } })
    fireEvent.change(within(dialog).getByLabelText(t.proxies.host), { target: { value: 'tls.example' } })
    fireEvent.change(within(dialog).getByLabelText(t.proxies.port), { target: { value: '443' } })
    fireEvent.change(within(dialog).getByLabelText(t.proxies.username), { target: { value: 'u1' } })
    fireEvent.change(within(dialog).getByLabelText(t.proxies.password), { target: { value: 's3cr3t' } })

    fireEvent.click(within(dialog).getByRole('button', { name: t.proxies.addSubmit }))
    expect(await within(dialog).findByText(t.errors.proxy_host)).toBeTruthy()

    fireEvent.click(within(dialog).getByRole('button', { name: t.proxies.addSubmit }))
    expect(addProxy).toHaveBeenLastCalledWith(expect.objectContaining({
      label: 'TLS Gate',
      scheme: 'https',
      host: 'tls.example',
      port: 443,
      username: 'u1',
      password: 's3cr3t',
    }))
    expect(await screen.findByText(t.proxies.added(1))).toBeTruthy()
    expect(screen.queryByRole('dialog', { name: t.proxies.newTitle })).toBeNull()
  })

  it('imports proxy list with explicit https scheme or defaultScheme selector', async () => {
    importProxies.mockResolvedValueOnce({ added: 2, failed: [], unreachable: [] })
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    await screen.findByText('1.2.3.4')

    const textarea = screen.getByRole('textbox', { name: t.proxies.addTitle })
    const schemeSelect = screen.getByLabelText(t.proxies.scheme) as HTMLSelectElement
    expect([...schemeSelect.options].map((o) => o.value)).toEqual(['auto', 'http', 'https', 'socks5'])

    fireEvent.change(schemeSelect, { target: { value: 'https' } })
    fireEvent.change(textarea, { target: { value: 'gw.example:10001:u:p\nhttp://gw.example:10002:u:p' } })

    const importBtn = screen.getByRole('button', { name: t.proxies.import })
    fireEvent.click(importBtn)

    expect(importProxies).toHaveBeenCalledWith(
      'https://gw.example:10001:u:p\nhttp://gw.example:10002:u:p',
      '',
    )
  })

  it('opens the rightbar drawer when clicking a proxy row or clicking edit button', async () => {
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    const ip = await screen.findByText('1.2.3.4')
    const row = ip.closest('tr')!

    fireEvent.click(row)
    const drawer = await screen.findByRole('complementary', { name: t.proxies.drawerLabel('gw.example:1') })
    expect(drawer).toBeTruthy()
    expect(screen.queryByRole('dialog', { name: t.proxies.editTitle })).toBeNull()

    fireEvent.click(within(drawer).getByRole('button', { name: t.drawer.close }))
    expect(screen.queryByRole('complementary')).toBeNull()

    const editBtn = within(row).getByRole('button', { name: t.proxies.rename })
    fireEvent.click(editBtn)
    expect(await screen.findByRole('complementary', { name: t.proxies.drawerLabel('gw.example:1') })).toBeTruthy()
  })

  it('filters proxies via search field in the toolbar', async () => {
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    await screen.findByText('1.2.3.4')

    const searchInput = screen.getByLabelText(t.proxies.search)
    fireEvent.change(searchInput, { target: { value: '9.9.9.9' } })

    expect(screen.getByText('9.9.9.9')).toBeTruthy()
    expect(screen.queryByText('1.2.3.4')).toBeNull()

    fireEvent.change(searchInput, { target: { value: 'nonexistent-proxy' } })
    expect(screen.getByText(t.profiles.noMatchTitle)).toBeTruthy()
  })

  it('switches tabs in the proxy drawer to view network and used-by profiles', async () => {
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    const ip = await screen.findByText('1.2.3.4')
    fireEvent.click(ip.closest('tr')!)

    const drawer = await screen.findByRole('complementary', { name: t.proxies.drawerLabel('gw.example:1') })
    expect(within(drawer).getByText(t.proxies.connection)).toBeTruthy()

    fireEvent.click(within(drawer).getByRole('tab', { name: t.proxies.tabNetwork }))
    expect(within(drawer).getByText('America/New_York')).toBeTruthy()

    fireEvent.click(within(drawer).getByRole('tab', { name: new RegExp(t.proxies.tabUsedBy) }))
    expect(within(drawer).getByText('Kênh A')).toBeTruthy()
    expect(within(drawer).getByText('Kênh E')).toBeTruthy()
  })

  it('edits proxy scheme, host, port, username and password from the drawer', async () => {
    render(<ConfirmProvider><ToastProvider><ProxiesPage onChanged={vi.fn()} /></ToastProvider></ConfirmProvider>)
    const ip = await screen.findByText('1.2.3.4')
    fireEvent.click(ip.closest('tr')!)

    const drawer = await screen.findByRole('complementary', { name: t.proxies.drawerLabel('gw.example:1') })
    fireEvent.click(within(drawer).getByRole('button', { name: t.proxies.editConnection }))

    fireEvent.change(within(drawer).getByLabelText(t.proxies.scheme), { target: { value: 'socks5' } })
    fireEvent.change(within(drawer).getByLabelText(t.proxies.host), { target: { value: 'new-entry.example' } })
    fireEvent.change(within(drawer).getByLabelText(t.proxies.port), { target: { value: '20005' } })
    fireEvent.change(within(drawer).getByLabelText(t.proxies.username), { target: { value: 'newuser' } })
    fireEvent.change(within(drawer).getByLabelText(t.proxies.password), { target: { value: 'newpass' } })
    fireEvent.click(within(drawer).getByRole('button', { name: t.proxies.saveConnection }))

    expect(await screen.findByText(t.proxies.connectionSaved)).toBeTruthy()
    expect(updateProxy).toHaveBeenCalledWith('1', expect.objectContaining({
      label: 'gw.example:1',
      scheme: 'socks5',
      host: 'new-entry.example',
      port: 20005,
      username: 'newuser',
      password: 'newpass',
    }))
  })
})
