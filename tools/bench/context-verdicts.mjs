// SPDX-License-Identifier: AGPL-3.0-or-later

export const PERMISSION_WORDS = { prompt: 'ask', default: 'ask', granted: 'granted', denied: 'denied' };

export const COMMON = ['ua', 'platform', 'languages', 'hwc', 'mem', 'tz', 'locale', 'canvas', 'webgl'];



export const VOLATILE = ['href', 'at'];

function same(a, b) {
  return JSON.stringify(a) === JSON.stringify(b);
}

export function normalize(context) {
  const values = {};
  const absent = new Set();
  for (const [key, value] of Object.entries(context || {})) {
    if (key === 'errors') continue;
    if (value === undefined) { absent.add(key); continue; }
    values[key] = value;
  }
  for (const key of absent) delete values[key];
  return { values, absent: [...absent].sort(), errors: [...(context?.errors || [])].sort() };
}

export function evaluate(run) {
  const contexts = Object.entries(run?.contexts || {});
  const disagreements = [];
  const unexpectedAbsences = [];
  const errors = [];
  if (contexts.length < 4) {
    return { pass: false, reason: `only ${contexts.length} contexts reported, want at least 4`, disagreements, unexpectedAbsences, errors };
  }
  for (const field of COMMON) {
    const seen = [];
    const missingIn = [];
    for (const [name, ctx] of contexts) {
      const { values } = normalize(ctx);
      if (values[field] !== undefined) seen.push([name, values[field]]);
      else missingIn.push(name);
    }
    if (missingIn.length === contexts.length) {
      unexpectedAbsences.push({ field, context: '*', reason: 'no context answered it' });
    } else {
      for (const name of missingIn) unexpectedAbsences.push({ field, context: name, reason: 'missing' });
    }
    if (seen.length < 2) continue;
    const [, first] = seen[0];
    const differing = seen.filter(([, value]) => !same(value, first));
    if (differing.length) {
      disagreements.push({ field, values: seen.map(([name, value]) => ({ context: name, value })) });
    }
  }
  for (const [name, ctx] of contexts) {
    const values = normalize(ctx).values;
    if (values.screen !== undefined && values.permissions !== undefined &&
        values.notification !== undefined) {
      const a = PERMISSION_WORDS[values.permissions];
      const b = PERMISSION_WORDS[values.notification];
      if (a !== b) {
        disagreements.push({ field: 'permissions/notification', values: [
          { context: name, value: values.permissions },
          { context: name + '.notification', value: values.notification },
        ] });
      }
    }
    const wd = values.webdriver;
    if (wd !== undefined && wd !== false) disagreements.push({ field: 'webdriver', values: [{ context: name, value: wd }] });
    for (const error of ctx?.errors || []) errors.push({ context: name, error });
  }
  return {
    pass: disagreements.length === 0 && unexpectedAbsences.length === 0 && errors.length === 0,
    disagreements, unexpectedAbsences, errors,
    contexts: contexts.map(([name]) => name),
  };
}

export function identityDiff(a, b) {
  const left = normalize(a?.contexts?.main);
  const right = normalize(b?.contexts?.main);
  const moved = [];
  for (const field of [...new Set([...Object.keys(left.values), ...Object.keys(right.values)])]) {
    if (VOLATILE.includes(field)) continue;
    if (!same(left.values[field], right.values[field])) {
      moved.push({ field, before: left.values[field], after: right.values[field] });
    }
  }
  return { pass: moved.length === 0, moved };
}

export function summary(verdict) {
  if (verdict.pass) return verdict.contexts ? `PASS contexts=${verdict.contexts.length}` : 'PASS identity';
  const parts = [];
  if (verdict.reason) parts.push(verdict.reason);
  if (verdict.disagreements?.length) parts.push(`disagreements=${verdict.disagreements.map((d) => d.field).join(',')}`);
  if (verdict.unexpectedAbsences?.length) parts.push(`absences=${verdict.unexpectedAbsences.map((a) => a.field).join(',')}`);
  if (verdict.errors?.length) parts.push(`errors=${verdict.errors.length}`);
  if (verdict.moved?.length) parts.push(`moved=${verdict.moved.map((m) => m.field).join(',')}`);
  return `FAIL ${parts.join(' ')}`;
}
