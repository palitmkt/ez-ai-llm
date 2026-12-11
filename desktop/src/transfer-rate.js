import { formatBytes } from './model-list.js';

const WINDOW_MS = 2000;
const IDLE_MS = 3000;

export function recordTransfer(samples, { phase, written }, now) {
  if (phase !== 'transferring') return [];
  const next = { now, written };
  const previous = samples.at(-1);
  if (!previous || written < previous.written || now - previous.now >= IDLE_MS) return [next];
  if (now <= previous.now) return [...samples.slice(0, -1), next];
  const recent = samples.filter(sample => sample.now >= now - WINDOW_MS);
  return [...(recent.length ? recent : [previous]), next];
}

export function transferRate(samples, now) {
  const end = samples.at(-1);
  if (!end) return null;
  if (now - end.now >= IDLE_MS) return 0;
  const start = samples[0];
  return start === end ? null : (end.written - start.written) * 1000 / (end.now - start.now);
}

export function formatRate(rate, locale) {
  return rate == null ? '—' : `${formatBytes(rate, locale, false)}/s`;
}
