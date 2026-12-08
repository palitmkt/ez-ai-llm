import assert from 'node:assert/strict';
import { test } from 'node:test';
import { sortedVariants, formatBytes } from '../src/model-list.js';

test('ranks memory estimates without hiding large or unknown variants', () => {
  const variants = [{fit: 'insufficient', bytes: 30}, {fit: 'caution', bytes: 15}, {fit: 'likely', bytes: 12}, {fit: 'caution', bytes: 8}];
  assert.deepEqual(sortedVariants(variants).map(v => v.bytes), [12, 8, 15, 30]);
  assert.equal(variants[0].bytes, 30);
});

test('uses binary units for memory and does not interpret unknown as zero', () => {
  assert.equal(formatBytes(2 ** 30, 'en'), '1 GiB');
  assert.equal(formatBytes(null, 'en'), '—');
});
