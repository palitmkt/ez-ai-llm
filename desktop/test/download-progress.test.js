import assert from 'node:assert/strict';
import { test } from 'node:test';
import { downloadProgress } from '../src/download-progress.js';

const files = ['part-1.gguf', 'part-2.gguf'];
const phase = (file, status, written, total) => ({ file, phase: status, written, total });

test('sums resumed bytes and verified shards without counting engine downloads', () => {
  assert.equal(downloadProgress(files, 200, [
    phase(files[0], 'complete', 100, 100),
    phase(files[1], 'transferring', 51, 100),
    phase('engine.zip', 'transferring', 10_000, 30_000),
  ]), 75);
});

test('never rounds up to complete before the last byte or verification', () => {
  assert.equal(downloadProgress(files, 500, [
    phase(files[0], 'complete', 250, 250), phase(files[1], 'verifying', 0, 250),
  ]), 50);
  assert.equal(downloadProgress(files, 500, [
    phase(files[0], 'complete', 250, 250), phase(files[1], 'transferring', 250, 250),
  ]), 99);
  assert.equal(downloadProgress(files, 500, files.map(file => phase(file, 'complete', 250, 250))), 100);
});

test('omits the percentage when the size is unknown', () => {
  assert.equal(downloadProgress(files, 0, []), null);
});
