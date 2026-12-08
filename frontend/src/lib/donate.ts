// SPDX-License-Identifier: AGPL-3.0-or-later

export type DonateLink = { id: 'github' | 'stripe'; url: string }

export const donateLinks: DonateLink[] = [
  { id: 'github', url: 'https://github.com/sponsors/D0bby999' },
  { id: 'stripe', url: 'https://donate.stripe.com/5kQaEW4es59c0Ey9reejK00' },
]

export const shownDonateLinks = () => donateLinks.filter((l) => l.url)
