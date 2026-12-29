import React, { useEffect, useState } from 'react';
import {
  type AppearancePrefs,
  type ContrastChoice,
  type ThemeChoice,
  type ThemeSeeds,
  applyAppearance,
  applyTheme,
  getPresetsForMode,
  hasCustomSeeds,
  isValidHex,
  normalizeHex,
  readAppearance,
  readTheme,
  resolveSeeds,
  resolveTheme,
  saveAppearance,
  saveTheme,
} from '../lib/theme';

export interface AppearanceSettingsProps {
  theme?: ThemeChoice;
  onThemeChange?: (choice: ThemeChoice) => void;
  themeLabels?: { system: string; light: string; dark: string };
}

const rowStyle: React.CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'space-between',
  gap: 12,
  padding: '8px 0',
  borderBottom: '1px solid var(--line-soft)',
};

const labelStyle: React.CSSProperties = {
  fontSize: 13,
  fontWeight: 500,
  color: 'var(--ink)',
};

function SeedRow({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (hex: string) => void;
}) {
  const [draft, setDraft] = useState(value);

  useEffect(() => {
    setDraft(value);
  }, [value]);

  const handleTextChange = (event: React.ChangeEvent<HTMLInputElement>) => {
    const raw = event.target.value;
    setDraft(raw);
    const prefixed = raw.startsWith('#') ? raw : `#${raw}`;
    if (prefixed.length === 7 && isValidHex(prefixed)) {
      onChange(normalizeHex(prefixed, value));
    }
  };

  const handleTextBlur = () => {
    const prefixed = draft.trim().startsWith('#') ? draft.trim() : `#${draft.trim()}`;
    if (isValidHex(prefixed)) {
      const normalized = normalizeHex(prefixed, value);
      setDraft(normalized);
      if (normalized !== value) onChange(normalized);
    } else {
      setDraft(value);
    }
  };

  return (
    <div style={rowStyle}>
      <span style={labelStyle}>{label}</span>
      <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
        <input
          type="color"
          aria-label={`${label} color`}
          value={value}
          onChange={(e) => onChange(normalizeHex(e.target.value, value))}
          style={{
            width: 26,
            height: 26,
            padding: 2,
            borderRadius: 6,
            border: '1px solid var(--ctl-border)',
            background: 'var(--ctl)',
            cursor: 'pointer',
          }}
        />
        <input
          type="text"
          className="input mono"
          aria-label={`${label} hex`}
          value={draft}
          spellCheck={false}
          maxLength={7}
          onChange={handleTextChange}
          onBlur={handleTextBlur}
          style={{ width: 88, height: 28, fontSize: 12 }}
        />
      </div>
    </div>
  );
}

export function AppearanceSettings({
  theme: controlledTheme,
  onThemeChange,
  themeLabels,
}: AppearanceSettingsProps) {
  const [internalTheme, setInternalTheme] = useState<ThemeChoice>(() => readTheme());
  const [prefs, setPrefs] = useState<AppearancePrefs>(() => readAppearance());
  const [prefersDark, setPrefersDark] = useState<boolean>(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return true;
    return window.matchMedia('(prefers-color-scheme: dark)')?.matches ?? true;
  });

  const theme = controlledTheme ?? internalTheme;
  const resolvedMode = resolveTheme(theme, prefersDark);
  const presets = getPresetsForMode(resolvedMode);
  const activePresetId = resolvedMode === 'dark' ? prefs.darkPreset : prefs.lightPreset;
  const seeds = resolveSeeds(prefs, resolvedMode);
  const customized = hasCustomSeeds(prefs, resolvedMode);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    if (!mq?.addEventListener) return;
    const onChange = (event: MediaQueryListEvent) => setPrefersDark(event.matches);
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener?.('change', onChange);
  }, []);

  useEffect(() => {
    return applyTheme(theme);
  }, [theme]);

  const updatePrefs = (next: AppearancePrefs) => {
    setPrefs(next);
    saveAppearance(next);
    applyAppearance(next, resolvedMode);
  };

  const handleThemeSelect = (next: ThemeChoice) => {
    if (controlledTheme === undefined) setInternalTheme(next);
    saveTheme(next);
    onThemeChange?.(next);
  };

  const handleContrastSelect = (contrast: ContrastChoice) => {
    updatePrefs({ ...prefs, contrast });
  };

  const handlePresetChange = (presetId: string) => {
    if (resolvedMode === 'dark') {
      const { darkSeeds: _d, ...rest } = prefs;
      updatePrefs({ ...rest, darkPreset: presetId });
    } else {
      const { lightSeeds: _l, ...rest } = prefs;
      updatePrefs({ ...rest, lightPreset: presetId });
    }
  };

  const handleSeedChange = (key: keyof ThemeSeeds, hex: string) => {
    if (resolvedMode === 'dark') {
      updatePrefs({ ...prefs, darkSeeds: { ...prefs.darkSeeds, [key]: hex } });
    } else {
      updatePrefs({ ...prefs, lightSeeds: { ...prefs.lightSeeds, [key]: hex } });
    }
  };

  const handleResetSeeds = () => {
    if (resolvedMode === 'dark') {
      const { darkSeeds: _d, ...rest } = prefs;
      updatePrefs(rest);
    } else {
      const { lightSeeds: _l, ...rest } = prefs;
      updatePrefs(rest);
    }
  };

  const labels = themeLabels ?? { system: 'System', light: 'Light', dark: 'Dark' };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
      <div style={rowStyle}>
        <span style={labelStyle}>Theme</span>
        <div className="seg" role="group" aria-label="Theme">
          {(['system', 'light', 'dark'] as const).map((choice) => (
            <button
              key={choice}
              type="button"
              aria-pressed={theme === choice}
              onClick={() => handleThemeSelect(choice)}
            >
              {labels[choice]}
            </button>
          ))}
        </div>
      </div>

      <div style={rowStyle}>
        <span style={labelStyle}>Contrast</span>
        <div className="seg" role="group" aria-label="Contrast">
          {(['default', 'strong'] as const).map((c) => (
            <button
              key={c}
              type="button"
              aria-pressed={prefs.contrast === c}
              onClick={() => handleContrastSelect(c)}
            >
              {c === 'default' ? 'Default' : 'Strong'}
            </button>
          ))}
        </div>
      </div>

      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          marginTop: 14,
          marginBottom: 4,
        }}
      >
        <span style={{ fontSize: 12.5, fontWeight: 600, color: 'var(--ink-soft)' }}>
          {resolvedMode === 'dark' ? 'Dark Theme' : 'Light Theme'}
        </span>
        {customized && (
          <button type="button" className="btn sm" onClick={handleResetSeeds}>
            Reset
          </button>
        )}
      </div>

      <div style={rowStyle}>
        <span style={labelStyle}>Preset</span>
        <select
          className="input"
          aria-label="Theme preset"
          value={activePresetId}
          onChange={(e) => handlePresetChange(e.target.value)}
          style={{ minWidth: 168, height: 30 }}
        >
          {presets.map((preset) => (
            <option key={preset.id} value={preset.id}>
              {preset.label}
            </option>
          ))}
        </select>
      </div>

      <SeedRow
        label="Background"
        value={seeds.background}
        onChange={(hex) => handleSeedChange('background', hex)}
      />
      <SeedRow
        label="Foreground"
        value={seeds.foreground}
        onChange={(hex) => handleSeedChange('foreground', hex)}
      />
      <SeedRow
        label="Accent"
        value={seeds.accent}
        onChange={(hex) => handleSeedChange('accent', hex)}
      />
    </div>
  );
}
