import test from 'node:test';
import assert from 'node:assert/strict';
import { formatRate, recordTransfer, transferRate } from '../src/transfer-rate.js';

const sample = (samples, ms, written, phase = 'transferring') => recordTransfer(samples, { phase, written }, ms);

test('measures only new bytes after resume, and clears a stale rate', () => {
  let samples = sample([], 100, 8_000_000_000);
  assert.equal(transferRate(samples, 100), null);
  samples = sample(samples, 600, 8_001_000_000);
  assert.equal(transferRate(samples, 600), 2_000_000);
  assert.equal(formatRate(transferRate(samples, 600), 'en'), '2 MB/s');
  assert.equal(transferRate(samples, 3600), 0);
  assert.equal(formatRate(250, 'en'), '250 B/s');
});

test('uses recent samples and resets when the byte count or phase resets', () => {
  let samples = sample([], 0, 0);
  samples = sample(samples, 1000, 1000);
  samples = sample(samples, 2000, 4000);
  samples = sample(samples, 3000, 7000);
  assert.equal(transferRate(samples, 3000), 3000);
  assert.equal(transferRate(sample(samples, 4000, 0), 4000), null);
  assert.deepEqual(sample(samples, 4000, 7000, 'complete'), []);
});
