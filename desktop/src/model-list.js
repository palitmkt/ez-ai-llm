const rank = { likely: 0, caution: 1, insufficient: 2 };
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
