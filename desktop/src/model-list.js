const rank = { likely: 0, caution: 1, insufficient: 2 };

export const vramTiers = [8, 12, 16, 24, 32, 64, 128];
export const pages = ['home', 'installed', 'downloads'];

export function hasPresetData(model) {
  return !!model?.presets?.length;
}

export function selectableModels(models, page, downloadTier = 'auto') {
  return models.flatMap(model => {
    const variants = model.variants.filter(variant => page === 'installed' ? variant.weights_present : variant.downloadable);
    if (!variants.length) return [];
    if (page === 'installed') return [{ ...model, variants }];
    if (!hasPresetData(model)) return downloadTier === 'auto' ? [{ ...model, variants }] : [];

    const byId = new Map(variants.map(variant => [variant.id, variant]));
    let offer;
    for (const preset of model.presets) {
      if (!byId.has(preset.variant_id)) continue;
      if (downloadTier === 'auto' ? !preset.matches_hardware : preset.vram_gb !== downloadTier) continue;
      if (!offer || preset.vram_gb > offer.vram_gb) offer = preset;
    }
    return offer ? [{ ...model, offer, variants: [byId.get(offer.variant_id)] }] : [];
  });
}

export function localTierOptions(model, variant) {
  if (!variant?.weights_present) return [];
  return (model?.presets ?? []).filter(preset => preset.variant_id === variant.id)
    .sort((a, b) => a.vram_gb - b.vram_gb);
}

export function resolveLocalTier(options, choice) {
  return options.find(preset => preset.vram_gb === choice)
    ?? options.find(preset => preset.is_default)
    ?? options.filter(preset => preset.matches_hardware).at(-1)
    ?? options[0];
}

export function launchContext(variant, preset) {
  const last = preset ? preset.last_context : variant?.last_context;
  const max = variant?.max_context ?? 65536;
  return Number.isSafeInteger(last) && last > 0 && last <= max ? last : Math.min(65536, max);
}

export function canStart(variant, context) {
  return !!variant?.supported && variant.installed
    && Number.isSafeInteger(context) && context > 0 && context <= variant.max_context;
}

export function operationSelection(model, variant, backend, preset, context, apiKey) {
  return {
    model: model.id, variant: variant.id, backend, context, api_key: apiKey,
    ...(preset ? { vram_gb: preset.vram_gb } : {}),
  };
}

export function sortedVariants(variants) {
  return [...variants].sort((a, b) => rank[a.fit] - rank[b.fit] || a.bytes - b.bytes);
}

export function formatBytes(bytes, locale, binary = true) {
  if (bytes == null) return '—';
  const unit = binary ? 1024 : 1000;
  const labels = binary ? ['B', 'KiB', 'MiB', 'GiB', 'TiB'] : ['B', 'KB', 'MB', 'GB', 'TB'];
  let index = 0;
  while (bytes >= unit && index < labels.length - 1) { bytes /= unit; index++; }
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(bytes)} ${labels[index]}`;
}
