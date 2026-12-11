import assert from 'node:assert/strict';
import { test } from 'node:test';
import { messages } from '../src/language.js';
import { canStart, formatBytes, launchContext, localTierOptions, operationSelection, pages, resolveLocalTier, selectableModels, sortedVariants, vramTiers } from '../src/model-list.js';

test('opens the home dashboard first regardless of installed models', () => {
  assert.deepEqual(pages, ['home', 'installed', 'downloads']);
});

test('excludes incomplete downloads from the local library', () => {
  const models = [{id: 'qwen', variants: [{id: 'partial', installed: false}]}];
  assert.deepEqual(selectableModels(models, 'installed'), []);
});

test('offers only supported multimodal packages for new downloads', () => {
  const multimodal = {id: 'vision', downloadable: true};
  const models = [{id: 'mixed', variants: [{id: 'text'}, multimodal, {id: 'unsupported', downloadable: false}]}, {id: 'text-only', variants: [{id: 'old', installed: true}]}];
  assert.deepEqual(selectableModels(models, 'downloads'), [{id: 'mixed', variants: [multimodal]}]);
});

test('keeps existing local model weights visible while missing add-ons are not launchable', () => {
  const variants = [{id: 'old-text', weights_present: true, installed: true}, {id: 'needs-projector', weights_present: true, installed: false}, {id: 'missing-weights', weights_present: false}];
  assert.deepEqual(selectableModels([{id: 'local', variants}], 'installed'), [{id: 'local', variants: variants.slice(0, 2)}]);
});

test('ranks memory estimates without hiding large or unknown variants', () => {
  const variants = [{fit: 'insufficient', bytes: 30}, {fit: 'caution', bytes: 15}, {fit: 'likely', bytes: 12}, {fit: 'caution', bytes: 8}];
  assert.deepEqual(sortedVariants(variants).map(v => v.bytes), [12, 8, 15, 30]);
  assert.equal(variants[0].bytes, 30);
});

test('uses binary units for memory and does not interpret unknown as zero', () => {
  assert.equal(formatBytes(2 ** 30, 'en'), '1 GiB');
  assert.equal(formatBytes(null, 'en'), '—');
});

const tier = (vram_gb, variant_id, extra = {}) => ({ vram_gb, variant_id, min_ram_gb: 8, context: 4096, matches_hardware: true, is_default: false, ...extra });

test('auto download offers one hardware-matched tier per family without exposing legacy variants', () => {
  const model = {
    id: 'qwen', name: 'Qwen', presets: [
      tier(16, 'medium'), tier(8, 'small'), tier(24, 'medium', { matches_hardware: false }),
      tier(32, 'unsupported'), tier(64, 'missing'),
    ],
    variants: [{ id: 'small', downloadable: true }, { id: 'medium', downloadable: true }, { id: 'unsupported', downloadable: false }]
  };
  assert.deepEqual(selectableModels([model], 'downloads'), [{ ...model, offer: model.presets[0], variants: [model.variants[1]] }]);
  const noMatch = { ...model, presets: model.presets.map(preset => ({ ...preset, matches_hardware: false })) };
  assert.deepEqual(selectableModels([noMatch], 'downloads'), []);
});

test('manual tiers hide families with no exact offer and never reveal unmatched legacy choices', () => {
  const legacy = { id: 'legacy', presets: [], variants: [{ id: 'old', downloadable: true }] };
  const model = { id: 'curated', presets: [tier(16, 'medium')], variants: [{ id: 'medium', downloadable: true }, { id: 'large', downloadable: true }] };
  assert.deepEqual(vramTiers, [8, 12, 16, 24, 32, 64, 128]);
  assert.deepEqual(selectableModels([legacy, model], 'downloads', 24), []);
  assert.deepEqual(selectableModels([legacy, model], 'downloads', 16), [{ ...model, offer: model.presets[0], variants: [model.variants[0]] }]);
});

test('keeps legacy fixture selectors and omits vram_gb when the model has no preset data', () => {
  const variants = [{ id: 'one', downloadable: true }, { id: 'two', downloadable: true }];
  const model = { id: 'legacy', presets: [], variants };
  assert.deepEqual(selectableModels([model], 'downloads', 'auto'), [{ ...model, variants }]);
  assert.deepEqual(operationSelection(model, variants[1], 'cuda', null, 8192, 'key'), { model: 'legacy', variant: 'two', backend: 'cuda', context: 8192, api_key: 'key' });
  assert.deepEqual(operationSelection(model, variants[1], 'cuda', tier(16, 'two'), 8192, 'key'), { model: 'legacy', variant: 'two', backend: 'cuda', context: 8192, api_key: 'key', vram_gb: 16 });
});

test('local tiers share installed weights and preserve the saved default', () => {
  const small = tier(8, 'shared'), large = tier(16, 'shared', { is_default: true, matches_hardware: false, context: 8192 });
  const weights = { id: 'shared', weights_present: true }, missing = { id: 'missing', weights_present: false }, legacy = { id: 'legacy', weights_present: true };
  const model = { id: 'qwen', presets: [large, small, tier(24, 'missing', { is_default: true })], variants: [weights, missing, legacy] };
  const local = selectableModels([model], 'installed', 128)[0];
  assert.deepEqual(local.variants, [weights, legacy]);
  assert.deepEqual(localTierOptions(local, weights), [small, large]);
  assert.deepEqual(localTierOptions(local, missing), []);
  assert.deepEqual(localTierOptions(local, legacy), []);
  assert.equal(resolveLocalTier(localTierOptions(local, weights), 24), large);
  const chosen = resolveLocalTier(localTierOptions(local, weights), 8);
  assert.deepEqual(operationSelection(local, weights, 'vulkan', chosen, 8192, ''), { model: 'qwen', variant: 'shared', backend: 'vulkan', context: 8192, api_key: '', vram_gb: 8 });
});

test('keeps an exact manual offer downloadable even when it does not match hardware', () => {
  const model = { id: 'curated', presets: [tier(16, 'shared', { matches_hardware: false })], variants: [{ id: 'shared', downloadable: true, weights_present: false }] };
  const visible = selectableModels([model], 'downloads', 16)[0];
  assert.equal(visible.offer.matches_hardware, false);
  assert.equal(visible.variants[0].downloadable, true);
  assert.deepEqual(operationSelection(visible, visible.variants[0], 'cpu', visible.offer, 8192, null), { model: 'curated', variant: 'shared', backend: 'cpu', context: 8192, api_key: null, vram_gb: 16 });
});

test('all local versions require complete assets and a valid context', () => {
  const variant = { id: 'shared', weights_present: true, installed: false, supported: true, max_context: 8192 };
  assert.equal(canStart(variant, 4096), false);
  const ready = { ...variant, installed: true };
  for (const invalid of ['', 0, -1, 1.5, 8193]) assert.equal(canStart(ready, invalid), false);
  assert.equal(canStart(ready, 4096), true);
});

test('context defaults to 64K unless limited and recalls only the matching version and tier', () => {
  assert.equal(launchContext({ max_context: 131072 }), 65536);
  assert.equal(launchContext({ max_context: 4096 }), 4096);
  const version = { max_context: 131072, last_context: 8192 };
  assert.equal(launchContext(version), 8192);
  assert.equal(launchContext(version, { last_context: 24576 }), 24576);
  assert.equal(launchContext(version, { context: 32768 }), 65536);
  assert.equal(launchContext({ max_context: 4096, last_context: 8192 }), 4096);
});

test('every supported language has tier controls, empty states and a params.ini error', () => {
  const keys = ['vram_tier', 'minimum_ram', 'download_size', 'preset_context', 'preset_context_hint',
    'preset_downloaded', 'tier_saved', 'tier_mismatch', 'tier_auto_empty', 'tier_manual_empty', 'tier_legacy_hint', 'params_invalid'];
  for (const locale of ['zh-TW', 'zh-CN', 'en', 'ja', 'ko']) {
    for (const key of keys) assert.ok(messages[locale][key]?.trim(), `${locale}: ${key}`);
    assert.match(messages[locale].params_invalid, /params\.ini/);
  }
});
