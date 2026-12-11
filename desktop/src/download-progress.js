export function downloadProgress(files, total, updates) {
  if (!files.length || total <= 0) return null;
  const rows = updates.filter(row => files.includes(row.file));
  if (files.every(file => rows.some(row => row.file === file && row.phase === 'complete'))) return 100;
  const written = rows.reduce((sum, row) => sum + (row.phase === 'complete' ? row.total : row.phase === 'transferring' ? row.written : 0), 0);
  return Math.min(99, Math.floor(100 * written / total));
}
