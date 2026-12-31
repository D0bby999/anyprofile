// SPDX-License-Identifier: AGPL-3.0-or-later
// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { t } from '../i18n'

const api = {
  CopyDiagnostics: vi.fn(() => Promise.resolve()),
  SubmitFeedback: vi.fn(() => Promise.resolve({ id: 'fb-test-1' })),
  ProAccountStatus: vi.fn(() => Promise.resolve({ signedIn: false, email: '', name: '', error: '' })),
}
vi.mock('../api', async (orig) => ({ ...(await orig<typeof import('../api')>()), Api: api }))
const { SupportSettings } = await import('./support-settings')
const { ToastProvider } = await import('./toast')

afterEach(() => {
  cleanup()
  vi.clearAllMocks()
  api.ProAccountStatus.mockResolvedValue({ signedIn: false, email: '', name: '', error: '' })
  api.SubmitFeedback.mockResolvedValue({ id: 'fb-test-1' })
})

describe('SupportSettings', () => {
  it('copies diagnostics and shows confirmation', async () => {
    render(<ToastProvider><SupportSettings /></ToastProvider>)
    fireEvent.click(screen.getByRole('button', { name: t.support.copy }))
    await waitFor(() => expect(api.CopyDiagnostics).toHaveBeenCalledOnce())
    expect(await screen.findByText(t.support.copied)).toBeTruthy()
  })

  it('pre-fills signed-in Pro email and submits feedback with opt-in diagnostics', async () => {
    api.ProAccountStatus.mockResolvedValueOnce({ signedIn: true, email: 'pro@example.com', name: 'Pro', error: '' })
    render(<ToastProvider><SupportSettings /></ToastProvider>)
    fireEvent.click(screen.getByRole('button', { name: t.support.sendFeedback }))

    const emailInput = screen.getByLabelText(t.feedback.emailLabel) as HTMLInputElement
    await waitFor(() => expect(emailInput.value).toBe('pro@example.com'))

    fireEvent.click(screen.getByRole('button', { name: t.feedback.kinds.feature }))
    fireEvent.click(screen.getByRole('button', { name: '5★' }))
    fireEvent.change(screen.getByLabelText(t.feedback.messageLabel), {
      target: { value: 'Please add dark theme presets for Mobile Studio.' },
    })
    fireEvent.click(screen.getByRole('checkbox'))

    const buttons = screen.getAllByRole('button', { name: t.feedback.submit })
    fireEvent.click(buttons[buttons.length - 1])

    await waitFor(() => expect(api.SubmitFeedback).toHaveBeenCalledWith({
      kind: 'feature',
      rating: 5,
      message: 'Please add dark theme presets for Mobile Studio.',
      email: 'pro@example.com',
      includeDiagnostics: true,
      page: 'settings',
    }))
    expect(await screen.findByText(t.feedback.sent)).toBeTruthy()
  })

  it('keeps email blank when signed out, preserves draft on offline error, and blocks double submit', async () => {
    let rejectFirst!: (err: Error) => void
    api.SubmitFeedback.mockImplementationOnce(() => new Promise((_, rej) => { rejectFirst = rej }))

    render(<ToastProvider><SupportSettings /></ToastProvider>)
    fireEvent.click(screen.getByRole('button', { name: t.support.sendFeedback }))

    const emailInput = screen.getByLabelText(t.feedback.emailLabel) as HTMLInputElement
    await waitFor(() => expect(api.ProAccountStatus).toHaveBeenCalledOnce())
    expect(emailInput.value).toBe('')

    const msgInput = screen.getByLabelText(t.feedback.messageLabel) as HTMLTextAreaElement
    fireEvent.change(msgInput, { target: { value: 'Offline retry message test' } })

    const buttons = screen.getAllByRole('button', { name: t.feedback.submit })
    const submitBtn = buttons[buttons.length - 1]
    fireEvent.click(submitBtn)
    fireEvent.click(submitBtn) // second click while in flight must be ignored
    expect(api.SubmitFeedback).toHaveBeenCalledTimes(1)

    rejectFirst(new Error('could not reach feedback server'))
    expect(await screen.findByRole('alert')).toBeTruthy()
    expect(msgInput.value).toBe('Offline retry message test')

    // Escape closes the dialog cleanly
    fireEvent.keyDown(window, { key: 'Escape' })
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
  })
})
