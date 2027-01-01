// SPDX-License-Identifier: AGPL-3.0-or-later
// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { service } from '../api'
import { ToastProvider } from '../components/toast'
import { MediaPage } from './media-page'

const mockStatus = vi.fn()
const mockInstall = vi.fn()
const mockDownload = vi.fn()
const mockChooseDir = vi.fn()
const mockReveal = vi.fn()

vi.mock('../api', async () => {
  const actual = await vi.importActual<typeof import('../api')>('../api')
  return {
    ...actual,
    copyText: vi.fn().mockResolvedValue(undefined),
    Api: {
      ...actual.Api,
      MediaToolStatus: () => mockStatus(),
      InstallMediaTool: () => mockInstall(),
      DownloadMedia: (req: unknown) => mockDownload(req),
      ChooseMediaDir: () => mockChooseDir(),
      RevealPath: (p: string) => mockReveal(p),
    },
  }
})

afterEach(() => {
  cleanup()
  localStorage.clear()
  vi.clearAllMocks()
})

const sampleProfiles = [
  service.ProfileRow.createFrom({ id: 'p1', serial: 1, name: 'Studio US', state: 'running', sites: ['youtube'], tags: [] }),
]

describe('MediaPage', () => {
  it('downloads a URL with selected profile and format and records it in history', async () => {
    mockStatus.mockResolvedValue({ installed: true, managed: false, path: '/opt/homebrew/bin/yt-dlp', ffmpeg: true, defaultDir: '/tmp/Downloads' })
    mockDownload.mockResolvedValue({
      files: ['/tmp/Downloads/Clip [abc].mp4'],
      outDir: '/tmp/Downloads',
      title: 'Zack Short',
      extractor: 'Youtube',
      usedProfile: 'Studio US',
      usedCookies: true,
      usedProxy: true,
    })

    render(
      <ToastProvider>
        <MediaPage profiles={sampleProfiles} />
      </ToastProvider>,
    )

    await waitFor(() => expect(screen.getByText('yt-dlp ready')).toBeTruthy())

    fireEvent.change(screen.getByLabelText('Video or audio URL'), { target: { value: 'https://www.youtube.com/shorts/abc' } })
    fireEvent.change(screen.getByLabelText('Use profile session'), { target: { value: 'p1' } })
    fireEvent.click(screen.getByRole('button', { name: 'Download' }))

    await waitFor(() => expect(mockDownload).toHaveBeenCalledTimes(1))
    expect(mockDownload.mock.calls[0][0]).toMatchObject({
      url: 'https://www.youtube.com/shorts/abc',
      profile: 'p1',
      format: 'mp4',
      outDir: '/tmp/Downloads',
      playlist: false,
    })
    await waitFor(() => expect(screen.getByText('Zack Short')).toBeTruthy())
    expect(screen.getByText('Clip [abc].mp4')).toBeTruthy()
  })

  it('offers one-click yt-dlp install when missing', async () => {
    mockStatus.mockResolvedValue({ installed: false, managed: false, ffmpeg: true, defaultDir: '/tmp/Downloads' })
    mockInstall.mockResolvedValue({ installed: true, managed: true, path: '/tmp/tools/yt-dlp', ffmpeg: true, defaultDir: '/tmp/Downloads' })

    render(
      <ToastProvider>
        <MediaPage profiles={sampleProfiles} />
      </ToastProvider>,
    )

    const btn = await screen.findByRole('button', { name: 'Install yt-dlp' })
    fireEvent.click(btn)
    await waitFor(() => expect(mockInstall).toHaveBeenCalledTimes(1))
    await waitFor(() => expect(screen.getByText('yt-dlp managed')).toBeTruthy())
    expect(mockStatus).toHaveBeenCalledTimes(1)
  })
})
