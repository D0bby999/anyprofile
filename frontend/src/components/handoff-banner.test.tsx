// @vitest-environment jsdom
// SPDX-License-Identifier: AGPL-3.0-or-later
import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'
import { api } from '../api'

const FocusProfile = vi.fn(async (_id: string) => {})
const CompleteHandoff = vi.fn(async (_id: string) => {})
const CancelHandoff = vi.fn(async (_id: string) => {})

vi.mock('../api', async () => {
  const actual = await vi.importActual<typeof import('../api')>('../api')
  return {
    ...actual,
    Api: {
      ...actual.Api,
      FocusProfile: (id: string) => FocusProfile(id),
      CompleteHandoff: (id: string) => CompleteHandoff(id),
      CancelHandoff: (id: string) => CancelHandoff(id),
    },
  }
})

import { HandoffBanner } from './handoff-banner'

describe('HandoffBanner', () => {
  const sample = [
    api.Handoff.createFrom({
      profileId: 'p1',
      profileName: 'Affiliate Kinsta',
      reason: 'Solve reCAPTCHA checkbox',
      url: 'https://kinsta.com/affiliates/',
      startedAt: Date.now(),
    }),
  ]

  it('renders active handoff details and invokes actions', async () => {
    const onChanged = vi.fn()
    const onError = vi.fn()
    render(<HandoffBanner handoffs={sample} onChanged={onChanged} onError={onError} />)

    expect(screen.getByText(/Affiliate Kinsta/)).toBeTruthy()
    expect(screen.getByText('Solve reCAPTCHA checkbox')).toBeTruthy()
    expect(screen.getByText('kinsta.com')).toBeTruthy()

    fireEvent.click(screen.getByRole('button', { name: /focus/i }))
    await waitFor(() => expect(FocusProfile).toHaveBeenCalledWith('p1'))

    fireEvent.click(screen.getByRole('button', { name: /done/i }))
    await waitFor(() => expect(CompleteHandoff).toHaveBeenCalledWith('p1'))
    expect(onChanged).toHaveBeenCalled()

    fireEvent.click(screen.getByRole('button', { name: /cancel/i }))
    await waitFor(() => expect(CancelHandoff).toHaveBeenCalledWith('p1'))
  })

  it('renders nothing when there are no active handoffs', () => {
    const { container } = render(<HandoffBanner handoffs={[]} onChanged={vi.fn()} onError={vi.fn()} />)
    expect(container.firstChild).toBeNull()
  })
})
