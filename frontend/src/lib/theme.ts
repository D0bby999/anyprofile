// SPDX-License-Identifier: AGPL-3.0-or-later
export const STORAGE_PREFIX = 'anyprofile';

const THEME_STORAGE_KEY = `${STORAGE_PREFIX}.theme`;
const APPEARANCE_STORAGE_KEY = `${STORAGE_PREFIX}.appearance.v2`;

export type ThemeChoice = 'system' | 'light' | 'dark';
export type ResolvedTheme = 'light' | 'dark';
export type ContrastChoice = 'default' | 'strong';

export interface ThemeSeeds {
  background: string;
  foreground: string;
  accent: string;
}

export interface ThemePreset {
  id: string;
  label: string;
  mode: ResolvedTheme;
  seeds: ThemeSeeds;
  sidebar?: string;
  surface?: string;
  success?: string;
  danger?: string;
  warn?: string;
}

export interface AppearancePrefs {
  contrast: ContrastChoice;
  darkPreset: string;
  lightPreset: string;
  darkSeeds?: Partial<ThemeSeeds>;
  lightSeeds?: Partial<ThemeSeeds>;
}

const DEFAULT_DARK_PRESET: ThemePreset = {
  id: 'default-dark',
  label: 'Default Dark',
  mode: 'dark',
  seeds: { background: '#0c0f14', foreground: '#eef2f6', accent: '#5e88f0' },
  sidebar: '#131820',
  surface: '#131820',
  success: '#2dd48f',
  danger: '#f0584d',
  warn: '#e59a3d',
};

export const DARK_PRESETS: readonly [ThemePreset, ...ThemePreset[]] = [
  DEFAULT_DARK_PRESET,
  {
    id: 'calm-carbon',
    label: 'Calm Carbon',
    mode: 'dark',
    seeds: { background: '#000000', foreground: '#f4f4f5', accent: '#60a5fa' },
    sidebar: '#111114',
    surface: '#111114',
  },
  {
    id: 'catppuccin-dark',
    label: 'Catppuccin',
    mode: 'dark',
    seeds: { background: '#1e1e2e', foreground: '#cdd6f4', accent: '#89b4fa' },
    sidebar: '#181825',
    surface: '#181825',
    success: '#a6e3a1',
    danger: '#f38ba8',
    warn: '#f9e2af',
  },
  {
    id: 'dracula',
    label: 'Dracula',
    mode: 'dark',
    seeds: { background: '#282a36', foreground: '#f8f8f2', accent: '#bd93f9' },
    sidebar: '#21222c',
    surface: '#21222c',
    success: '#50fa7b',
    danger: '#ff5555',
    warn: '#f1fa8c',
  },
  {
    id: 'everforest-dark',
    label: 'Everforest',
    mode: 'dark',
    seeds: { background: '#2d353b', foreground: '#d3c6aa', accent: '#a7c080' },
    sidebar: '#272e33',
    surface: '#272e33',
    success: '#a7c080',
    danger: '#e67e80',
    warn: '#dbbc7f',
  },
  {
    id: 'gruvbox-dark',
    label: 'Gruvbox Material',
    mode: 'dark',
    seeds: { background: '#282828', foreground: '#d4be98', accent: '#a9b665' },
    sidebar: '#1d2021',
    surface: '#1d2021',
    success: '#a9b665',
    danger: '#ea6962',
    warn: '#d8a657',
  },
  {
    id: 'monokai',
    label: 'Monokai',
    mode: 'dark',
    seeds: { background: '#272822', foreground: '#f8f8f2', accent: '#a6e22e' },
    sidebar: '#1e1f1c',
    surface: '#1e1f1c',
    success: '#a6e22e',
    danger: '#f92672',
    warn: '#e6db74',
  },
  {
    id: 'nord',
    label: 'Nord',
    mode: 'dark',
    seeds: { background: '#2e3440', foreground: '#eceff4', accent: '#88c0d0' },
    sidebar: '#272c36',
    surface: '#272c36',
    success: '#a3be8c',
    danger: '#bf616a',
    warn: '#ebcb8b',
  },
  {
    id: 'one-dark-pro',
    label: 'One Dark Pro',
    mode: 'dark',
    seeds: { background: '#282c34', foreground: '#abb2bf', accent: '#61afef' },
    sidebar: '#21252b',
    surface: '#21252b',
    success: '#98c379',
    danger: '#e06c75',
    warn: '#e5c07b',
  },
  {
    id: 'tokyo-night',
    label: 'Tokyo Night',
    mode: 'dark',
    seeds: { background: '#1a1b26', foreground: '#c0caf5', accent: '#7aa2f7' },
    sidebar: '#16161e',
    surface: '#16161e',
    success: '#9ece6a',
    danger: '#f7768e',
    warn: '#e0af68',
  },
  {
    id: 'solarized-dark',
    label: 'Solarized Dark',
    mode: 'dark',
    seeds: { background: '#002b36', foreground: '#93a1a1', accent: '#268bd2' },
    sidebar: '#073642',
    surface: '#073642',
    success: '#859900',
    danger: '#dc322f',
    warn: '#b58900',
  },
  {
    id: 'vesper',
    label: 'Vesper',
    mode: 'dark',
    seeds: { background: '#101010', foreground: '#ffffff', accent: '#ffc799' },
    sidebar: '#161616',
    surface: '#161616',
    success: '#99ffe4',
    danger: '#ff8080',
    warn: '#ffc799',
  },
];

const DEFAULT_LIGHT_PRESET: ThemePreset = {
  id: 'default-light',
  label: 'Default Light',
  mode: 'light',
  seeds: { background: '#ecebe7', foreground: '#1b1a18', accent: '#3366e6' },
  sidebar: '#ffffff',
  surface: '#ffffff',
  success: '#12a150',
  danger: '#dc3b32',
  warn: '#d98324',
};

export const LIGHT_PRESETS: readonly [ThemePreset, ...ThemePreset[]] = [
  DEFAULT_LIGHT_PRESET,
  {
    id: 'clean-light',
    label: 'Clean Light',
    mode: 'light',
    seeds: { background: '#f7f7f8', foreground: '#111113', accent: '#2563eb' },
    sidebar: '#ffffff',
    surface: '#ffffff',
  },
  {
    id: 'catppuccin-light',
    label: 'Catppuccin',
    mode: 'light',
    seeds: { background: '#eff1f5', foreground: '#4c4f69', accent: '#1e66f5' },
    sidebar: '#e6e9ef',
    surface: '#e6e9ef',
    success: '#40a02b',
    danger: '#d20f39',
    warn: '#df8e1d',
  },
  {
    id: 'everforest-light',
    label: 'Everforest',
    mode: 'light',
    seeds: { background: '#fdf6e3', foreground: '#5c6a72', accent: '#8da101' },
    sidebar: '#f4f0d9',
    surface: '#f4f0d9',
    success: '#8da101',
    danger: '#f85552',
    warn: '#dfa000',
  },
  {
    id: 'gruvbox-light',
    label: 'Gruvbox Material',
    mode: 'light',
    seeds: { background: '#fbf1c7', foreground: '#3c3836', accent: '#6c782e' },
    sidebar: '#f2e5bc',
    surface: '#f2e5bc',
    success: '#6c782e',
    danger: '#c14a4a',
    warn: '#b47109',
  },
  {
    id: 'one-light',
    label: 'One Light',
    mode: 'light',
    seeds: { background: '#fafafa', foreground: '#383a42', accent: '#4078f2' },
    sidebar: '#f0f0f1',
    surface: '#f0f0f1',
    success: '#50a14f',
    danger: '#e45649',
    warn: '#c18401',
  },
  {
    id: 'solarized-light',
    label: 'Solarized Light',
    mode: 'light',
    seeds: { background: '#fdf6e3', foreground: '#586e75', accent: '#268bd2' },
    sidebar: '#eee8d5',
    surface: '#eee8d5',
    success: '#859900',
    danger: '#dc322f',
    warn: '#b58900',
  },
];

export const DEFAULT_APPEARANCE: AppearancePrefs = {
  contrast: 'default',
  darkPreset: DEFAULT_DARK_PRESET.id,
  lightPreset: DEFAULT_LIGHT_PRESET.id,
};

const HEX6_RE = /^#[0-9a-f]{6}$/i;
const HEX3_RE = /^#[0-9a-f]{3}$/i;

export function isValidHex(value: string): boolean {
  const trimmed = value.trim();
  return HEX6_RE.test(trimmed) || HEX3_RE.test(trimmed);
}

export function normalizeHex(value: string, fallback: string): string {
  const trimmed = value.trim().toLowerCase();
  if (HEX6_RE.test(trimmed)) return trimmed;
  if (HEX3_RE.test(trimmed)) {
    return `#${trimmed[1]}${trimmed[1]}${trimmed[2]}${trimmed[2]}${trimmed[3]}${trimmed[3]}`;
  }
  return fallback;
}

function hexToRgb(hex: string): [number, number, number] {
  const clean = normalizeHex(hex, '#000000').slice(1);
  return [
    parseInt(clean.slice(0, 2), 16),
    parseInt(clean.slice(2, 4), 16),
    parseInt(clean.slice(4, 6), 16),
  ];
}

function rgbToHex(r: number, g: number, b: number): string {
  const clamp = (n: number) => Math.max(0, Math.min(255, Math.round(n)));
  return '#' + [clamp(r), clamp(g), clamp(b)].map((n) => n.toString(16).padStart(2, '0')).join('');
}

function mixHex(baseHex: string, targetHex: string, weight: number): string {
  const w = Math.max(0, Math.min(1, weight));
  const [r1, g1, b1] = hexToRgb(baseHex);
  const [r2, g2, b2] = hexToRgb(targetHex);
  return rgbToHex(r1 + (r2 - r1) * w, g1 + (g2 - g1) * w, b1 + (b2 - b1) * w);
}

function rgba(hex: string, alpha: number): string {
  const [r, g, b] = hexToRgb(hex);
  return `rgba(${r}, ${g}, ${b}, ${Number(Math.max(0, Math.min(1, alpha)).toFixed(3))})`;
}

function relativeLuminance(hex: string): number {
  const [r, g, b] = hexToRgb(hex).map((c) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  }) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrastRatio(lumA: number, lumB: number): number {
  return (Math.max(lumA, lumB) + 0.05) / (Math.min(lumA, lumB) + 0.05);
}

const ON_FILL_DARK = '#0a0a0c';
const ON_FILL_LIGHT = '#ffffff';
const ON_FILL_DARK_LUM = relativeLuminance(ON_FILL_DARK);
const ON_FILL_LIGHT_LUM = relativeLuminance(ON_FILL_LIGHT);

function pickOnFill(bgHex: string): string {
  const lum = relativeLuminance(bgHex);
  return contrastRatio(lum, ON_FILL_DARK_LUM) >= contrastRatio(lum, ON_FILL_LIGHT_LUM)
    ? ON_FILL_DARK
    : ON_FILL_LIGHT;
}

function getDefaultStorage(): Storage | undefined {
  try {
    return typeof window !== 'undefined' ? window.localStorage : undefined;
  } catch {
    return undefined;
  }
}

function getSystemPrefersDark(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return true;
  return window.matchMedia('(prefers-color-scheme: dark)')?.matches ?? true;
}

function sanitizeSeeds(input: unknown): Partial<ThemeSeeds> | undefined {
  if (!input || typeof input !== 'object') return undefined;
  const raw = input as Record<string, unknown>;
  const out: Partial<ThemeSeeds> = {};
  if (typeof raw.background === 'string' && isValidHex(raw.background)) {
    out.background = normalizeHex(raw.background, '#000000');
  }
  if (typeof raw.foreground === 'string' && isValidHex(raw.foreground)) {
    out.foreground = normalizeHex(raw.foreground, '#f4f4f5');
  }
  if (typeof raw.accent === 'string' && isValidHex(raw.accent)) {
    out.accent = normalizeHex(raw.accent, '#60a5fa');
  }
  return Object.keys(out).length > 0 ? out : undefined;
}

export function getPresetsForMode(mode: ResolvedTheme): readonly ThemePreset[] {
  return mode === 'dark' ? DARK_PRESETS : LIGHT_PRESETS;
}

export function getPresetById(mode: ResolvedTheme, id: string): ThemePreset {
  const list = mode === 'dark' ? DARK_PRESETS : LIGHT_PRESETS;
  return list.find((preset) => preset.id === id) ?? list[0];
}

export function resolveSeeds(prefs: AppearancePrefs, mode: ResolvedTheme): ThemeSeeds {
  const preset = getPresetById(mode, mode === 'dark' ? prefs.darkPreset : prefs.lightPreset);
  const overrides = mode === 'dark' ? prefs.darkSeeds : prefs.lightSeeds;
  return {
    background: normalizeHex(overrides?.background ?? preset.seeds.background, preset.seeds.background),
    foreground: normalizeHex(overrides?.foreground ?? preset.seeds.foreground, preset.seeds.foreground),
    accent: normalizeHex(overrides?.accent ?? preset.seeds.accent, preset.seeds.accent),
  };
}

export function hasCustomSeeds(prefs: AppearancePrefs, mode: ResolvedTheme): boolean {
  const preset = getPresetById(mode, mode === 'dark' ? prefs.darkPreset : prefs.lightPreset);
  const resolved = resolveSeeds(prefs, mode);
  return (
    resolved.background !== preset.seeds.background.toLowerCase() ||
    resolved.foreground !== preset.seeds.foreground.toLowerCase() ||
    resolved.accent !== preset.seeds.accent.toLowerCase()
  );
}

export function readTheme(storage?: Pick<Storage, 'getItem'>): ThemeChoice {
  const store = storage ?? getDefaultStorage();
  if (!store) return 'system';
  try {
    const raw = store.getItem(THEME_STORAGE_KEY);
    if (raw === 'system' || raw === 'light' || raw === 'dark') return raw;
  } catch {}
  return 'system';
}

export function saveTheme(choice: ThemeChoice, storage?: Pick<Storage, 'setItem'>): void {
  const store = storage ?? getDefaultStorage();
  if (!store) return;
  try {
    store.setItem(THEME_STORAGE_KEY, choice);
  } catch {}
}

export function resolveTheme(choice: ThemeChoice, prefersDark: boolean): ResolvedTheme {
  if (choice === 'light' || choice === 'dark') return choice;
  return prefersDark ? 'dark' : 'light';
}

export function readAppearance(storage?: Pick<Storage, 'getItem'>): AppearancePrefs {
  const store = storage ?? getDefaultStorage();
  if (!store) return { ...DEFAULT_APPEARANCE };
  try {
    const raw = store.getItem(APPEARANCE_STORAGE_KEY);
    if (!raw) return { ...DEFAULT_APPEARANCE };
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    const contrast: ContrastChoice = parsed.contrast === 'strong' ? 'strong' : 'default';
    const darkPreset =
      typeof parsed.darkPreset === 'string'
        ? getPresetById('dark', parsed.darkPreset).id
        : DEFAULT_DARK_PRESET.id;
    const lightPreset =
      typeof parsed.lightPreset === 'string'
        ? getPresetById('light', parsed.lightPreset).id
        : DEFAULT_LIGHT_PRESET.id;
    const darkSeeds = sanitizeSeeds(parsed.darkSeeds);
    const lightSeeds = sanitizeSeeds(parsed.lightSeeds);
    return {
      contrast,
      darkPreset,
      lightPreset,
      ...(darkSeeds ? { darkSeeds } : {}),
      ...(lightSeeds ? { lightSeeds } : {}),
    };
  } catch {
    return { ...DEFAULT_APPEARANCE };
  }
}

export function saveAppearance(prefs: AppearancePrefs, storage?: Pick<Storage, 'setItem'>): void {
  const store = storage ?? getDefaultStorage();
  if (!store) return;
  try {
    store.setItem(APPEARANCE_STORAGE_KEY, JSON.stringify(prefs));
  } catch {}
}

function setSemanticTokens(
  style: CSSStyleDeclaration,
  name: 'success' | 'danger' | 'warn',
  color: string,
  isDark: boolean,
  strong: boolean,
): void {
  style.setProperty(`--${name}`, color);
  style.setProperty(`--${name}-soft`, rgba(color, isDark ? (strong ? 0.2 : 0.13) : (strong ? 0.15 : 0.1)));
  style.setProperty(`--${name}-line`, rgba(color, isDark ? (strong ? 0.5 : 0.32) : (strong ? 0.45 : 0.28)));
  style.setProperty(
    `--${name}-ink`,
    isDark ? mixHex(color, '#ffffff', 0.22) : mixHex(color, '#000000', 0.16),
  );
}

const MANAGED_CSS_VARS = [
  '--bg', '--sidebar', '--surface', '--surface-sunken', '--surface-hover', '--surface-active', '--raised',
  '--ink', '--ink-soft', '--muted', '--faint',
  '--line', '--line-soft', '--line-strong',
  '--accent', '--accent-hover', '--accent-fill', '--accent-fill-hover', '--accent-fill-press',
  '--accent-soft', '--accent-soft-hover', '--accent-line', '--accent-selection', '--accent-ink', '--on-fill',
  '--ctl', '--ctl-hover', '--ctl-border', '--scroll-thumb', '--ring',
  '--success', '--success-soft', '--success-line', '--success-ink',
  '--danger', '--danger-soft', '--danger-line', '--danger-ink',
  '--warn', '--warn-soft', '--warn-line', '--warn-ink',
  '--running-row', '--running-row-hover', '--agent-row', '--agent-row-hover', '--agent-row-pulse',
  '--success-fill', '--success-fill-hover', '--danger-fill', '--danger-fill-hover',
] as const;

export function applyAppearance(prefs: AppearancePrefs, modeOverride?: ResolvedTheme): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  const attrTheme = root.dataset.theme;
  const mode: ResolvedTheme =
    modeOverride ??
    (attrTheme === 'light' || attrTheme === 'dark'
      ? attrTheme
      : resolveTheme(readTheme(), getSystemPrefersDark()));

  const isDark = mode === 'dark';
  const strong = prefs.contrast === 'strong';
  const preset = getPresetById(mode, isDark ? prefs.darkPreset : prefs.lightPreset);
  const style = root.style;
  root.dataset.contrast = prefs.contrast;
  root.dataset.preset = preset.id;

  // Let tokens.css drive the exact original palette unless a preset, contrast, or seed override is active.
  const defaultId = isDark ? DEFAULT_DARK_PRESET.id : DEFAULT_LIGHT_PRESET.id;
  if (preset.id === defaultId && !strong && !hasCustomSeeds(prefs, mode)) {
    for (const prop of MANAGED_CSS_VARS) style.removeProperty(prop);
    return;
  }

  const seeds = resolveSeeds(prefs, mode);

  const bg = seeds.background;
  const fg = seeds.foreground;
  const accent = seeds.accent;

  const bgCustomized = bg !== preset.seeds.background.toLowerCase();
  const baseSurface = !bgCustomized
    ? (preset.surface ?? preset.sidebar ?? (isDark ? mixHex(bg, fg, 0.06) : mixHex(bg, '#ffffff', 0.65)))
    : isDark
      ? mixHex(bg, fg, 0.06)
      : mixHex(bg, '#ffffff', 0.65);

  const sidebar = !bgCustomized ? (preset.sidebar ?? baseSurface) : baseSurface;
  const surfaceSunken = isDark ? mixHex(bg, '#000000', 0.4) : mixHex(bg, fg, 0.04);
  const surfaceHover = rgba(fg, isDark ? (strong ? 0.095 : 0.06) : (strong ? 0.07 : 0.045));
  const surfaceActive = rgba(fg, isDark ? (strong ? 0.15 : 0.1) : (strong ? 0.11 : 0.08));
  const raised = isDark ? mixHex(baseSurface, fg, 0.055) : '#ffffff';

  style.setProperty('--bg', bg);
  style.setProperty('--sidebar', sidebar);
  style.setProperty('--surface', baseSurface);
  style.setProperty('--surface-sunken', surfaceSunken);
  style.setProperty('--surface-hover', surfaceHover);
  style.setProperty('--surface-active', surfaceActive);
  style.setProperty('--raised', raised);

  style.setProperty('--ink', fg);
  style.setProperty('--ink-soft', mixHex(fg, bg, strong ? 0.12 : 0.2));
  style.setProperty('--muted', mixHex(fg, bg, strong ? 0.26 : 0.38));
  style.setProperty('--faint', mixHex(fg, bg, strong ? 0.38 : 0.5));

  style.setProperty('--line', rgba(fg, strong ? 0.22 : 0.1));
  style.setProperty('--line-soft', rgba(fg, strong ? 0.13 : 0.06));
  style.setProperty('--line-strong', rgba(fg, strong ? 0.36 : 0.18));

  style.setProperty('--accent', accent);
  style.setProperty(
    '--accent-hover',
    isDark ? mixHex(accent, '#ffffff', 0.14) : mixHex(accent, '#000000', 0.12),
  );
  style.setProperty('--accent-fill', accent);
  style.setProperty(
    '--accent-fill-hover',
    isDark ? mixHex(accent, '#ffffff', 0.12) : mixHex(accent, '#000000', 0.1),
  );
  style.setProperty(
    '--accent-fill-press',
    isDark ? mixHex(accent, '#000000', 0.14) : mixHex(accent, '#000000', 0.2),
  );
  style.setProperty(
    '--accent-soft',
    rgba(accent, isDark ? (strong ? 0.22 : 0.16) : (strong ? 0.16 : 0.1)),
  );
  style.setProperty(
    '--accent-soft-hover',
    rgba(accent, isDark ? (strong ? 0.3 : 0.23) : (strong ? 0.23 : 0.16)),
  );
  style.setProperty(
    '--accent-line',
    rgba(accent, isDark ? (strong ? 0.54 : 0.36) : (strong ? 0.48 : 0.32)),
  );
  style.setProperty('--accent-selection', rgba(accent, isDark ? 0.28 : 0.2));
  style.setProperty(
    '--accent-ink',
    isDark ? mixHex(accent, '#ffffff', 0.24) : mixHex(accent, '#000000', 0.14),
  );
  style.setProperty('--on-fill', pickOnFill(accent));

  style.setProperty('--ctl', rgba(fg, isDark ? (strong ? 0.085 : 0.055) : (strong ? 0.05 : 0.03)));
  style.setProperty(
    '--ctl-hover',
    rgba(fg, isDark ? (strong ? 0.145 : 0.095) : (strong ? 0.095 : 0.065)),
  );
  style.setProperty('--ctl-border', rgba(fg, strong ? 0.28 : 0.14));
  style.setProperty('--scroll-thumb', rgba(fg, strong ? 0.28 : 0.18));
  style.setProperty('--ring', `0 0 0 1.5px ${rgba(accent, strong ? 0.85 : 0.65)}`);

  const success = preset.success ?? (isDark ? '#34d399' : '#059669');
  const danger = preset.danger ?? (isDark ? '#f87171' : '#dc2626');
  const warn = preset.warn ?? (isDark ? '#fbbf24' : '#d97706');
  setSemanticTokens(style, 'success', success, isDark, strong);
  setSemanticTokens(style, 'danger', danger, isDark, strong);
  setSemanticTokens(style, 'warn', warn, isDark, strong);

  // Extended row/fill tokens used by AnyProxy & AnyProfile
  style.setProperty('--running-row', rgba(success, isDark ? 0.09 : 0.07));
  style.setProperty('--running-row-hover', rgba(success, isDark ? 0.15 : 0.12));
  style.setProperty('--agent-row', rgba(accent, isDark ? 0.1 : 0.07));
  style.setProperty('--agent-row-hover', rgba(accent, isDark ? 0.16 : 0.12));
  style.setProperty('--agent-row-pulse', rgba(accent, isDark ? 0.22 : 0.16));
  style.setProperty('--success-fill', isDark ? mixHex(success, '#000000', 0.35) : success);
  style.setProperty('--success-fill-hover', isDark ? mixHex(success, '#000000', 0.22) : mixHex(success, '#000000', 0.12));
  style.setProperty('--danger-fill', isDark ? mixHex(danger, '#000000', 0.22) : danger);
  style.setProperty('--danger-fill-hover', isDark ? mixHex(danger, '#000000', 0.1) : mixHex(danger, '#000000', 0.12));
}

export function applyTheme(choice: ThemeChoice): () => void {
  saveTheme(choice);
  if (typeof document === 'undefined' || typeof window === 'undefined') {
    return () => {};
  }

  const mq =
    typeof window.matchMedia === 'function'
      ? window.matchMedia('(prefers-color-scheme: dark)')
      : null;

  const sync = (prefersDark: boolean) => {
    const resolved = resolveTheme(choice, prefersDark);
    const root = document.documentElement;
    root.dataset.theme = resolved;
    root.style.colorScheme = resolved;
    applyAppearance(readAppearance(), resolved);
  };

  sync(mq?.matches ?? true);

  if (choice !== 'system' || !mq) {
    return () => {};
  }

  const onChange = (event: MediaQueryListEvent) => sync(event.matches);
  mq.addEventListener?.('change', onChange);
  return () => mq.removeEventListener?.('change', onChange);
}
