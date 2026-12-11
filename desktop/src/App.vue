<script setup>
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import { Channel, invoke } from '@tauri-apps/api/core';
import { canStart, formatBytes, hasPresetData, launchContext, localTierOptions, operationSelection, pages, resolveLocalTier, selectableModels, sortedVariants, vramTiers } from './model-list';
import { downloadProgress } from './download-progress';
import { formatRate, recordTransfer, transferRate } from './transfer-rate';
import { messages, languages, systemLanguage } from './language';
import { dashboardMessages } from './dashboard-language';
import Dashboard from './Dashboard.vue';
import HermesHandoff from './HermesHandoff.vue';

const locale = ref(languages.includes(localStorage.getItem('language')) ? localStorage.getItem('language') : systemLanguage(navigator.language));
watch(locale, (value) => { document.documentElement.lang = value; localStorage.setItem('language', value); }, { immediate: true });
const t = (key) => dashboardMessages[locale.value][key] ?? messages[locale.value][key] ?? messages.en[key] ?? key;
const bytes = value => formatBytes(value, locale.value, false);
const number = value => new Intl.NumberFormat(locale.value).format(value);
const version = ref(''), clock = ref(0);
const info = ref(null), busy = ref(''), notice = ref(''), error = ref(null), active = ref(null);
const page = ref(pages[0]), pageHeading = ref(null);
const modelId = ref(''), variantId = ref(''), backend = ref('auto'), context = ref(launchContext());
const downloadTier = ref('auto'), localTierChoice = ref(null);
const files = ref([]);
const task = ref(null);
const removeDialog = ref(null), removal = ref(null);
const monitor = ref(null), checkedAt = ref(null), sampling = ref(false), sampleFailed = ref(false);
const service = ref(null), serviceLost = ref(false);
const apiKey = ref(''), keySettingsError = ref('');
const loginWanted = ref(false), loginEnabled = ref(null), loginError = ref(null);
const webuiError = ref(null), keyStatus = ref(''), manualKey = ref(''), keyField = ref(null);
const catalogHasTiers = computed(() => (info.value?.models ?? []).some(hasPresetData));
const tierFilterVisible = computed(() => page.value === 'downloads' && catalogHasTiers.value);
const hasLegacyDownloads = computed(() => info.value?.models.some(m => !hasPresetData(m) && m.variants.some(v => v.downloadable)));
const models = computed(() => page.value === 'home' ? [] : selectableModels(info.value?.models ?? [], page.value, tierFilterVisible.value ? downloadTier.value : 'auto'));
const model = computed(() => models.value.find(m => m.id === modelId.value));
const variants = computed(() => sortedVariants(model.value?.variants ?? []));
const variant = computed(() => variants.value.find(v => v.id === variantId.value));
const downloadPreset = computed(() => page.value === 'downloads' ? model.value?.offer : null);
const localTiers = computed(() => page.value === 'installed' ? localTierOptions(model.value, variant.value) : []);
const localPreset = computed(() => resolveLocalTier(localTiers.value, localTierChoice.value));
const localTier = computed({ get: () => localPreset.value?.vram_gb, set: value => { localTierChoice.value = value; } });
const description = computed(() => model.value?.description?.[locale.value] ?? model.value?.description?.en);

const showLocalSession = computed(() => page.value === 'installed' && !!active.value);
const selectedRunning = computed(() => active.value?.model_id === modelId.value && active.value?.variant_id === variantId.value);
const totalProgress = computed(() => task.value?.page === 'downloads' ? downloadProgress(task.value.files, task.value.bytes, files.value) : null);
const viewTask = computed(() => task.value?.page === page.value);
const visibleService = computed(() => service.value?.endpoint === active.value?.endpoint ? service.value : null);
watch(models, (list) => {
  if (!list.some(m => m.id === modelId.value)) modelId.value = list[0]?.id ?? '';
}, { flush: 'sync' });
function firstVariantId() { return variants.value.find(v => v.supported)?.id ?? variants.value[0]?.id ?? ''; }
watch(model, (next, previous) => {
  if (next?.id !== previous?.id || !variant.value) variantId.value = firstVariantId();
}, { flush: 'sync' });
watch([page, modelId, variantId, backend, () => info.value?.backend], () => {
  localTierChoice.value = null;
}, { flush: 'sync' });
watch([page, modelId, variantId, () => localPreset.value?.vram_gb,
  () => launchContext(variant.value, localPreset.value)], ([currentPage, , , , initialContext]) => {
  if (currentPage === 'installed') context.value = initialContext;
});
watch([page, modelId, variantId, downloadTier, localTierChoice], () => {
  if (!busy.value) { notice.value = ''; error.value = null; }
}, { flush: 'sync' });
watch(() => active.value?.endpoint, () => { webuiError.value = null; keyStatus.value = ''; manualKey.value = ''; });

let appliedBackend = 'auto';
function applyOverview(next) {
  if (backend.value !== 'auto' && !next.candidates.includes(backend.value)) backend.value = 'auto';
  appliedBackend = backend.value;
  info.value = next;
  active.value = next.active;
}
async function refresh(updateList = false) {
  if (busy.value || (updateList && info.value?.catalog_source === 'manual')) return;
  busy.value = updateList ? 'catalog_updating' : 'detecting'; error.value = null; notice.value = '';
  try {
    applyOverview(await invoke(updateList ? 'update_catalog' : 'overview', { backend: backend.value }));
    if (updateList) notice.value = 'catalog_updated';
  } catch (e) { backend.value = appliedBackend; error.value = e; } finally { busy.value = ''; }
}
const savedSelections = {};
async function showPage(next) {
  if (next === page.value) return;
  if (page.value !== 'home') savedSelections[page.value] = { model: modelId.value, variant: variantId.value };
  page.value = next;
  const saved = savedSelections[next];
  modelId.value = models.value.find(m => m.id === saved?.model)?.id ?? models.value[0]?.id ?? '';
  variantId.value = (saved?.model === modelId.value ? variants.value.find(v => v.id === saved.variant)?.id : undefined) ?? firstVariantId();
  if (next === 'home') void sample();
  await nextTick();
  pageHeading.value?.focus();
}
let readingService = false;
async function readService() {
  if (readingService || busy.value || !active.value) return;
  readingService = true;
  const previous = active.value;
  const detailed = page.value === 'home';
  try {
    const current = await invoke(detailed ? 'service_monitor' : 'active');
    if (busy.value || active.value !== previous) return;
    if (!current) {
      active.value = null; service.value = null; serviceLost.value = true; notice.value = 'exited';
    } else if (detailed) service.value = current;
  } catch { if (detailed && active.value === previous) service.value = null; }
  finally { readingService = false; }
}
async function sample() {
  if (sampling.value) return;
  sampling.value = true;
  try {
    monitor.value = await invoke('hardware_monitor');
    checkedAt.value = Date.now(); sampleFailed.value = false;
  } catch { sampleFailed.value = true; }
  finally { sampling.value = false; }
  await readService();
}
function askRemove() {
  if (!variant.value?.weights_present || busy.value || selectedRunning.value) return;
  removal.value = { model: modelId.value, variant: variantId.value, modelName: model.value.name, variantName: variant.value.name, size: variant.value.bytes };
  removeDialog.value.returnValue = '';
  removeDialog.value.showModal();
}
async function finishRemove() {
  const confirmed = removeDialog.value.returnValue === 'delete';
  const target = removal.value;
  removal.value = null;
  removeDialog.value.returnValue = '';
  if (!confirmed || !target || busy.value) return;
  busy.value = 'deleting'; error.value = null; notice.value = '';
  try {
    await invoke('delete_model', { model: target.model, variant: target.variant });
    if (task.value?.modelId === target.model && task.value?.variantId === target.variant) { task.value = null; files.value = []; }
    notice.value = 'deleted';
  } catch (e) { error.value = e; }
  // Refresh even after a disk error: some files may have been deleted successfully.
  try { applyOverview(await invoke('overview', { backend: backend.value })); }
  catch (e) { error.value ??= e; }
  finally { busy.value = ''; }
  if (page.value === 'installed') { await nextTick(); pageHeading.value?.focus(); }
}
async function perform(download) {
  if (busy.value || active.value || !variant.value?.supported) return;
  if (download ? page.value !== 'downloads' || !variant.value.downloadable : page.value !== 'installed' || !canStart(variant.value, context.value)) return;
  const preset = download ? downloadPreset.value : localPreset.value;
  const selection = operationSelection(model.value, variant.value, info.value.backend, preset,
    download ? (preset?.context ?? variant.value.context) : context.value, download ? null : apiKey.value);
  const history = preset ?? variant.value;
  busy.value = download ? 'downloading' : 'starting'; notice.value = ''; error.value = null;
  if (!download) {
    serviceLost.value = false;
    loginError.value = null;
    selection.login_start = loginWanted.value && loginEnabled.value !== null;
  }
  task.value = { page: page.value, model: model.value.name, variant: variant.value.name, tier: preset?.vram_gb, modelId: modelId.value, variantId: variantId.value, bytes: variant.value.bytes, files: variant.value.files };
  files.value = variant.value.files.map(file => ({ file, phase: 'waiting', written: 0, total: 0 }));
  const progress = new Channel();
  progress.onmessage = (message) => {
    const index = files.value.findIndex(p => p.file === message.file);
    const now = performance.now();
    clock.value = now;
    const update = { ...message, samples: recordTransfer(files.value[index]?.samples ?? [], message, now) };
    if (index < 0) files.value.push(update); else files.value[index] = update;
  };
  try {
    active.value = await invoke('perform', { download, progress, selection });
    if (download) applyOverview(await invoke('overview', { backend: backend.value }));
    else {
      if (!active.value.context_save_failed) history.last_context = active.value.context;
      keySettingsError.value = active.value.key_saved ? '' : 'api_key_save_failed';
      if (active.value.login_save_failed) loginError.value = { code: 'login_save_failed' };
      else if (selection.login_start) { loginEnabled.value = true; loginWanted.value = false; }
    }
    notice.value = download ? (preset ? 'preset_downloaded' : 'downloaded') : 'started';
  } catch (e) { error.value = e; }
  finally { busy.value = ''; if (page.value === 'home' && !download) void readService(); }
}
async function disableLogin() {
  if (busy.value || !loginEnabled.value) return;
  busy.value = 'login_disabling'; loginError.value = null;
  try { await invoke('disable_login_start'); loginEnabled.value = false; loginWanted.value = false; }
  catch (e) { loginError.value = e; }
  finally { busy.value = ''; }
}
async function stop() {
  if (busy.value) return;
  busy.value = 'stopping'; notice.value = ''; error.value = null;
  try { await invoke('stop'); active.value = null; service.value = null; serviceLost.value = false; notice.value = 'stopped'; }
  catch (e) { error.value = e; } finally { busy.value = ''; }
}
async function openWebui() {
  webuiError.value = null;
  try { await invoke('open_webui'); }
  catch (e) { if (active.value) webuiError.value = e.code ?? 'webui_open_failed'; }
}
async function copyWebuiKey() {
  const endpoint = active.value?.endpoint;
  if (!endpoint || !active.value.key_enabled) return;
  keyStatus.value = ''; manualKey.value = '';
  let key;
  try { key = await invoke('webui_key'); }
  catch (e) { if (active.value?.endpoint === endpoint) keyStatus.value = e.code ?? 'webui_key_failed'; return; }
  if (active.value?.endpoint !== endpoint) return;
  try {
    await navigator.clipboard.writeText(key);
    if (active.value?.endpoint === endpoint) keyStatus.value = 'webui_key_copied';
  } catch {
    if (active.value?.endpoint !== endpoint) return;
    keyStatus.value = 'webui_copy_failed'; manualKey.value = key;
    await nextTick();
    keyField.value?.select();
  }
}
let poll, rateClock;
onMounted(async () => {
  invoke('app_version').then(value => { version.value = value; }).catch(() => {});
  busy.value = 'detecting';
  try { apiKey.value = await invoke('saved_api_key'); }
  catch { keySettingsError.value = 'api_key_load_failed'; }
  let restored;
  try {
    const { configured, pending } = await invoke('login_start_status');
    loginEnabled.value = configured;
    if (pending) {
      busy.value = 'login_starting';
      restored = await invoke('restore_login_model');
    }
  }
  catch (e) { loginError.value = e; }
  busy.value = '';
  await refresh();
  if (restored && active.value) notice.value = 'started';
  void sample();
  rateClock = setInterval(() => { if (busy.value === 'downloading') clock.value = performance.now(); }, 500);
  poll = setInterval(() => { if (page.value === 'home') void sample(); else void readService(); }, 5000);
});
onUnmounted(() => { clearInterval(poll); clearInterval(rateClock); });
</script>

<template>
  <div class="shell">
    <header class="top">
      <div><span class="mark" aria-hidden="true">EZ</span><strong>ez-ai-llm</strong><small v-if="version" class="version">v{{ version }}</small></div>
      <select v-model="locale" :aria-label="t('language')">
        <option v-for="(label, id) in { 'zh-TW': '繁體中文', 'zh-CN': '简体中文', en: 'English', ja: '日本語', ko: '한국어' }" :key="id" :value="id">{{ label }}</option>
      </select>
    </header>
    <div class="workspace">
      <aside class="sidebar">
        <nav class="model-nav" :aria-label="t('model_pages')">
          <button v-for="item in pages" :key="item" type="button" :aria-current="page === item ? 'page' : undefined" @click="showPage(item)">{{ t(item) }}</button>
        </nav>
        <div class="state" :class="{ online: active }"><span class="dot" aria-hidden="true"/>{{ t(active ? 'online' : busy === 'starting' ? 'loading' : 'offline') }}</div>
      </aside>
      <main>
        <div class="intro">
          <div><h1 id="page-heading" ref="pageHeading" tabindex="-1">{{ t(page) }}</h1><p>{{ t(`${page}_intro`) }}</p></div>
          <button v-if="page === 'home'" class="quiet" type="button" :disabled="sampling" @click="sample()">{{ t('monitor_refresh') }}</button>
          <button v-else-if="page === 'downloads' && info" class="quiet" type="button" :disabled="!!busy || info.catalog_source === 'manual'" @click="refresh(true)">{{ t('catalog_refresh') }}</button>
        </div>
        <p class="status" role="status">{{ busy ? t(busy) : notice ? t(notice) : '' }}</p>
        <div v-if="error" class="error" role="alert">
          <strong>{{ t(error.code ?? 'internal') }}</strong><p v-if="error.detail || typeof error === 'string'">{{ error.detail || error }}</p>
        </div>
        <div v-if="loginError && page !== 'downloads'" class="error" role="alert">
          <strong>{{ t(loginError.code ?? 'internal') }}</strong><p v-if="loginError.detail">{{ loginError.detail }}</p>
        </div>
        <p v-if="active?.context_save_failed && page !== 'downloads'" class="error" role="alert">{{ t('context_save_failed') }}</p>
        <Dashboard v-if="page === 'home'" :t="t" :locale="locale" :info="info" :active="active" :service="visibleService" :busy="busy" :lost="serviceLost" :sample="monitor" :sample-failed="sampleFailed" :checked-at="checkedAt" />
        <section v-else-if="info" class="panel operate" :aria-label="t(page)">
          <p v-if="page === 'downloads' && info.catalog_source === 'manual'" class="hint">{{ t('catalog_manual_hint') }}</p>
          <search v-if="tierFilterVisible" class="tier-filter" :aria-label="t('vram_tier')">
            <label for="download-tier">{{ t('vram_tier') }}
              <select id="download-tier" name="download_tier" v-model="downloadTier" :disabled="!!busy"
                :aria-describedby="downloadTier !== 'auto' && hasLegacyDownloads ? 'legacy-tiers-note' : undefined">
                <option value="auto">{{ t('auto') }}</option>
                <option v-for="tier in vramTiers" :key="tier" :value="tier">{{ tier }} GB</option>
              </select>
            </label>
            <small v-if="downloadTier !== 'auto' && hasLegacyDownloads" id="legacy-tiers-note" class="hint">{{ t('tier_legacy_hint') }}</small>
          </search>
          <div v-if="!showLocalSession && !models.length && !tierFilterVisible" class="empty-view">
            <p>{{ t(page === 'installed' ? 'empty_installed' : 'empty') }}</p>
            <button v-if="page === 'installed'" type="button" class="primary" @click="showPage('downloads')">{{ t('downloads') }}</button>
          </div>
          <p v-if="page === 'downloads' && active" class="hint">{{ t('running') }}</p>
          <div v-if="page === 'installed' && loginEnabled" class="login-registration">
            <span>{{ t('login_enabled') }}</span>
            <button type="button" :disabled="!!busy" @click="disableLogin">{{ t('login_disable') }}</button>
          </div>
          <form v-if="!showLocalSession && (models.length || tierFilterVisible)" method="post" aria-labelledby="page-heading" @submit.prevent="perform(page === 'downloads')">
          <fieldset :disabled="!!busy">
            <legend class="visually-hidden">{{ t(page) }}</legend>
            <div class="fields">
              <label v-if="models.length">{{ t('model') }}<select name="model" v-model="modelId"><option v-for="m in models" :key="m.id" :value="m.id">{{ m.name }}</option></select></label>
              <label>{{ t('backend') }}<select name="backend" v-model="backend" @change="refresh()">
                <option value="auto">{{ t('auto') }} ({{ t(info.backend) }})</option>
                <option v-for="option in info.candidates" :key="option" :value="option">{{ t(option) }}</option>
              </select></label>
            </div>
            <p v-if="description" class="description">{{ description }}</p>
            <small v-if="model?.license" class="licence">{{ model.license }}</small>
            <template v-if="variant">
              <template v-if="downloadPreset">
                <dl class="tier-summary">
                  <div><dt>{{ t('vram_tier') }}</dt><dd>{{ downloadPreset.vram_gb }} GB</dd></div>
                  <div><dt>{{ t('minimum_ram') }}</dt><dd>{{ number(downloadPreset.min_ram_gb) }} GiB</dd></div>
                  <div><dt>{{ t('download_size') }}</dt><dd>{{ bytes(variant.bytes) }}</dd></div>
                  <div><dt>{{ t('variant') }}</dt><dd>{{ variant.name }}<small v-if="variant.installed"> · {{ t('files_present') }}</small></dd></div>
                </dl>
                <p v-if="!downloadPreset.matches_hardware" class="tier-warning" role="status">{{ t('tier_mismatch') }}</p>
              </template>
              <div v-else class="fields versions" :class="{ 'download-fields': page === 'downloads' }">
                <label>{{ t('variant') }}<select name="variant" v-model="variantId">
                  <option v-for="v in variants" :key="v.id" :value="v.id">{{ v.name }} · {{ bytes(v.bytes) }}{{ page === 'downloads' && v.installed ? ` · ${t('files_present')}` : '' }}</option>
                </select></label>
              </div>
              <div v-if="localPreset" class="versions local-tier">
                <label for="local-tier">{{ t('vram_tier') }}
                  <select id="local-tier" name="vram_gb" v-model="localTier">
                    <option v-for="preset in localTiers" :key="preset.vram_gb" :value="preset.vram_gb">{{ preset.vram_gb }} GB{{ preset.is_default ? ` · ${t('tier_saved')}` : '' }}</option>
                  </select>
                </label>
                <p v-if="!localPreset.matches_hardware" class="tier-warning" role="status">{{ t('tier_mismatch') }}</p>
              </div>
              <div v-if="page === 'installed'" class="versions context-field">
                <label for="model-context">{{ t('context') }}
                  <input id="model-context" name="context" v-model.number="context" type="number" min="1" :max="variant.max_context" step="1" required aria-describedby="context-help" />
                </label>
                <small id="context-help" class="hint">{{ t('context_range') }} 1–{{ number(variant.max_context) }} · {{ t('context_help') }}</small>
                <small v-if="localPreset && context !== localPreset.context" class="hint">{{ t('preset_context') }}: {{ number(localPreset.context) }} · {{ t('preset_context_hint') }}</small>
              </div>
              <div v-if="page === 'installed' && !localPreset && variant.fit !== 'caution'" class="fit-note" :class="variant.fit">
                <strong>{{ t(variant.fit) }}</strong><span>{{ t(variant.reason) }}</span>
              </div>
              <small v-if="page === 'installed' && !localPreset && variant.fit !== 'caution' && context !== variant.context" class="hint">{{ t('estimate_hint') }}</small>
              <p v-if="!variant.supported" class="hint">{{ t('unsupported') }}</p>
              <p v-else-if="page === 'installed' && !variant.installed" class="hint">{{ t('missing_assets') }}</p>
              <div v-if="page === 'installed'" class="api-key-field">
                <label>API Key<input name="api_key" v-model="apiKey" type="password" maxlength="256" aria-describedby="api-key-help" autocomplete="off" spellcheck="false" /></label>
                <small id="api-key-help" class="hint">{{ t('api_key_help') }}</small>
                <p v-if="keySettingsError" class="hint" role="alert">{{ t(keySettingsError) }}</p>
              </div>
              <div v-if="page === 'installed' && loginEnabled !== null" class="login-option">
                <label class="login-label">
                  <input name="login_start" v-model="loginWanted" type="checkbox" aria-describedby="login-start-help" />
                  {{ t('login_start') }}
                </label>
                <small id="login-start-help" class="hint">{{ t('login_start_help') }}</small>
              </div>
              <div class="actions">
                <button v-if="page === 'downloads'" type="submit" class="primary" :disabled="!!active || !variant.supported || !variant.downloadable">{{ t('download') }}</button>
                <template v-else>
                  <button type="submit" class="primary" :disabled="!!active || !variant.installed || !variant.supported">{{ t('start') }}</button>
                  <button type="button" class="danger-outline" :disabled="selectedRunning" @click="askRemove">{{ t('delete_model') }}</button>
                </template>
              </div>
              <small v-if="page === 'downloads'" class="hint">{{ t('multimodal_download') }}</small>
            </template>
            <p v-else class="hint" role="status">{{ t(downloadTier === 'auto' ? 'tier_auto_empty' : 'tier_manual_empty') }}</p>
          </fieldset>
          </form>
          <div v-if="showLocalSession" class="session">
            <div><strong>{{ active.model }} · {{ active.variant }}</strong><small>{{ t(active.backend) }}</small></div>
            <button type="button" :disabled="!!busy" @click="stop">{{ t('stop') }}</button>
          </div>
          <section v-if="showLocalSession" class="webui" aria-labelledby="webui-title">
            <h3 id="webui-title">Llama Chat</h3>
            <p>{{ t(active.key_enabled ? 'webui_hint' : 'webui_no_key') }}</p>
            <p v-if="keySettingsError" class="hint" role="alert">{{ t(keySettingsError) }}</p>
            <div class="actions">
              <button type="button" class="primary" :disabled="!!busy" @click="openWebui">{{ t('webui_open') }}</button>
              <button v-if="active.key_enabled" type="button" :disabled="!!busy" @click="copyWebuiKey">{{ t('webui_copy_key') }}</button>
              <HermesHandoff :key="active.pid" :pid="active.pid" :locale="locale" :disabled="!!busy" />
            </div>
            <small class="hint"><code>{{ active.endpoint }}</code></small>
            <p v-if="webuiError" class="error" role="alert">{{ t(webuiError) }}</p>
            <small class="hint" role="status">{{ keyStatus ? t(keyStatus) : '' }}</small>
            <label v-if="manualKey">{{ t('webui_key_label') }}<input ref="keyField" :value="manualKey" readonly autocomplete="off" spellcheck="false" /></label>
          </section>
          <div v-if="viewTask" class="progress-area">
            <h2>{{ t(page === 'downloads' ? 'download_progress' : 'files') }}</h2>
            <p class="hint">{{ task.model }} · {{ task.variant }}<span v-if="task.tier"> · {{ task.tier }} GB</span></p>
            <div v-if="totalProgress !== null" class="aggregate-progress">
              <div class="file-line"><span id="model-progress-label">{{ t('weights_progress') }}</span><strong>{{ new Intl.NumberFormat(locale, { style: 'percent' }).format(totalProgress / 100) }}</strong></div>
              <progress aria-labelledby="model-progress-label" :value="totalProgress" max="100" />
            </div>
            <ul>
              <li v-for="(file, i) in files" :key="file.file">
                <div class="file-line"><span :id="`file-${i}`">{{ file.file }}</span><small>{{ t(file.phase) }}</small></div>
                <template v-if="file.phase === 'transferring'"><progress :aria-labelledby="`file-${i}`" :value="file.written" :max="file.total" /><small>{{ bytes(file.written) }} / {{ bytes(file.total) }}<span v-if="busy === 'downloading'" class="transfer-rate"> · {{ t('speed') }}：{{ formatRate(transferRate(file.samples, clock), locale) }}</span></small></template>
                <progress v-else-if="busy && ['verifying', 'loading'].includes(file.phase)" :aria-labelledby="`file-${i}`" />
              </li>
            </ul>
          </div>
        </section>
      </main>
    </div>
    <dialog ref="removeDialog" aria-labelledby="remove-title" aria-describedby="remove-warning" @close="finishRemove">
      <h1 id="remove-title">{{ t('delete_confirm') }}</h1>
      <p v-if="removal" class="delete-target"><strong>{{ removal.modelName }} · {{ removal.variantName }}</strong><br>{{ t('delete_size') }}：{{ bytes(removal.size) }}</p>
      <p id="remove-warning">{{ t('delete_warning') }}</p>
      <div class="actions">
        <button type="button" autofocus @click="removeDialog.close('cancel')">{{ t('cancel') }}</button>
        <button type="button" class="danger" @click="removeDialog.close('delete')">{{ t('delete_permanent') }}</button>
      </div>
    </dialog>
  </div>
</template>
