<script setup>
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import { Channel, invoke } from '@tauri-apps/api/core';
import { formatBytes, sortedVariants } from './model-list';
import { messages, languages, systemLanguage } from './language';

const locale = ref(languages.includes(localStorage.getItem('language')) ? localStorage.getItem('language') : systemLanguage(navigator.language));
watch(locale, (value) => { document.documentElement.lang = value; localStorage.setItem('language', value); }, { immediate: true });
const t = (key) => messages[locale.value][key] ?? messages.en[key] ?? key;
const bytes = (value, binary = true) => formatBytes(value, locale.value, binary);
const info = ref(null), busy = ref(''), notice = ref(''), error = ref(null), active = ref(null);
const modelId = ref(''), variantId = ref(''), backend = ref('auto'), context = ref(2048);
const files = ref([]), acknowledged = ref(false);
const model = computed(() => info.value?.models.find(m => m.id === modelId.value));
const variants = computed(() => sortedVariants(model.value?.variants ?? []));
const variant = computed(() => variants.value.find(v => v.id === variantId.value));
const description = computed(() => model.value?.description?.[locale.value] ?? model.value?.description?.en);
const valid = computed(() => variant.value?.supported && Number.isSafeInteger(context.value) && context.value > 0 && context.value <= variant.value.max_context);
watch(model, () => { if (!variant.value) variantId.value = variants.value.find(v => v.supported)?.id ?? variants.value[0]?.id ?? ''; }, { flush: 'sync' });
watch(variant, value => { if (value) context.value = value.context; });
watch([variantId, modelId, context, backend], () => { acknowledged.value = false; });
watch([variantId, modelId, backend], () => { files.value = []; notice.value = ''; error.value = null; });

async function refresh() {
  if (busy.value) return;
  busy.value = 'detecting'; error.value = null;
  try {
    const next = await invoke('overview', { backend: backend.value });
    if (backend.value !== 'auto' && !next.candidates.includes(backend.value)) backend.value = 'auto';
    info.value = next; active.value = next.active;
    if (!next.models.some(m => m.id === modelId.value)) modelId.value = next.models[0]?.id ?? '';
  } catch (e) { error.value = e; } finally { busy.value = ''; }
}
async function perform(download) {
  if (busy.value || active.value || !valid.value) return;
  busy.value = download ? 'downloading' : 'starting'; notice.value = ''; error.value = null;
  files.value = variant.value.files.map(file => ({ file, phase: 'waiting', written: 0, total: 0 }));
  const progress = new Channel();
  progress.onmessage = (message) => {
    const index = files.value.findIndex(p => p.file === message.file);
    if (index < 0) files.value.push(message); else files.value[index] = message;
  };
  try {
    active.value = await invoke('perform', { download, progress, selection: {
      model: modelId.value, variant: variantId.value, backend: info.value.backend,
      context: download ? variant.value.context : context.value,
    } });
    notice.value = download ? 'downloaded' : 'started';
  } catch (e) { error.value = e; } finally { busy.value = ''; }
}
async function stop() {
  if (busy.value) return;
  busy.value = 'stopping'; notice.value = ''; error.value = null;
  try { await invoke('stop'); active.value = null; notice.value = 'stopped'; }
  catch (e) { error.value = e; } finally { busy.value = ''; }
}
let poll;
onMounted(() => {
  refresh();
  poll = setInterval(async () => {
    if (busy.value || !active.value) return;
    const previous = active.value;
    try {
      const current = await invoke('active');
      if (!busy.value && active.value === previous && !current) { active.value = null; notice.value = 'exited'; }
    } catch { /* retry the status read next time */ }
  }, 2000);
});
onUnmounted(() => clearInterval(poll));
</script>

<template>
  <div class="shell">
    <header class="top">
      <div><span class="mark" aria-hidden="true">EZ</span><strong>ez-ai-llm</strong></div>
      <select v-model="locale" :aria-label="t('language')">
        <option v-for="(label, id) in { 'zh-TW': '繁體中文', 'zh-CN': '简体中文', en: 'English', ja: '日本語', ko: '한국어' }" :key="id" :value="id">{{ label }}</option>
      </select>
    </header>
    <main>
      <div class="intro">
        <div><h1>{{ t('title') }}</h1><p>{{ t('intro') }}</p></div>
        <div class="state" :class="{ online: active }"><span class="dot"/>{{ t(active ? 'online' : 'offline') }}</div>
      </div>
      <p class="status" role="status">{{ busy ? t(busy) : notice ? t(notice) : '' }}</p>
      <div v-if="error" class="error" role="alert">
        <strong>{{ t(error.code ?? 'internal') }}</strong><p v-if="error.detail || typeof error === 'string'">{{ error.detail || error }}</p>
      </div>
      <div v-if="info" class="workspace">
        <aside>
          <section class="panel hardware">
            <div class="heading"><h2>{{ t('hardware') }}</h2><button class="quiet" type="button" :disabled="!!busy" @click="refresh">{{ t('refresh') }}</button></div>
            <dl>
              <div><dt>{{ t('ram') }}</dt><dd>{{ bytes(info.ram_available) }} / {{ bytes(info.ram_total) }}</dd></div>
              <div v-for="(gpu, index) in info.gpus" :key="index"><dt>{{ gpu.name }}</dt><dd>{{ t(gpu.memory) }}<br />{{ t('driver_budget') }}：{{ bytes(gpu.available) }}</dd></div>
            </dl>
          </section>
          <section class="panel location">
            <h2>{{ t('folder') }}</h2><p>{{ info.root }}</p><small>{{ t(info.local_catalog ? 'local_catalog' : 'bundled_catalog') }} · llama.cpp {{ info.build }}</small>
          </section>
        </aside>
        <section class="panel operate">
          <div class="heading"><h2>{{ t('select_model') }}</h2><span v-if="model?.license" class="licence">{{ model.license }}</span></div>
          <fieldset :disabled="!!busy || !!active">
            <div class="fields">
              <label>{{ t('model') }}<select v-model="modelId"><option v-for="m in info.models" :key="m.id" :value="m.id">{{ m.name }}</option></select></label>
              <label>{{ t('backend') }}<select v-model="backend" @change="refresh">
                <option value="auto">{{ t('auto') }} ({{ t(info.backend) }})</option>
                <option v-for="option in info.candidates" :key="option" :value="option">{{ t(option) }}</option>
              </select></label>
            </div>
            <p v-if="description" class="description">{{ description }}</p>
            <div class="fields versions">
              <label>{{ t('variant') }}<select v-model="variantId">
                <option v-for="v in variants" :key="v.id" :value="v.id">{{ v.name }} · {{ bytes(v.bytes, false) }} · {{ t(v.fit) }}</option>
              </select></label>
              <label>{{ t('context') }}<input v-model.number="context" type="number" min="1" :max="variant?.max_context" step="1" /></label>
            </div>
            <template v-if="variant">
              <div class="fit-note" :class="variant.fit"><strong>{{ t(variant.fit) }}</strong><span>{{ t(variant.reason) }}</span></div>
              <small class="hint" v-if="context !== variant.context">{{ t('estimate_hint') }}</small>
              <p v-if="!variant.supported">{{ t('unsupported') }}</p>
              <label v-if="variant.fit === 'insufficient'" class="ack"><input v-model="acknowledged" type="checkbox" />{{ t('ack') }}</label>
              <div class="actions">
                <button type="button" class="primary" :disabled="!variant.supported || (variant.fit === 'insufficient' && !acknowledged)" @click="perform(true)">{{ t('download') }}</button>
                <button type="button" :disabled="!valid || (variant.fit === 'insufficient' && !acknowledged)" @click="perform(false)">{{ t('start') }}</button>
              </div>
              <small class="hint">{{ t('text_only') }}</small>
            </template>
            <p v-else>{{ t('empty') }}</p>
          </fieldset>
          <div v-if="active" class="session">
            <div><strong>{{ active.model }} · {{ active.variant }}</strong><small>{{ t(active.backend) }} · {{ active.endpoint }}</small></div>
            <button type="button" :disabled="!!busy" @click="stop">{{ t('stop') }}</button>
          </div>
          <div v-if="files.length" class="progress-area">
            <h3>{{ t('files') }}</h3>
            <ul>
              <li v-for="(file, i) in files" :key="file.file">
                <div class="file-line"><span :id="`file-${i}`">{{ file.file }}</span><small>{{ t(file.phase) }}</small></div>
                <template v-if="file.phase === 'transferring'"><progress :aria-labelledby="`file-${i}`" :value="file.written" :max="file.total" /><small>{{ bytes(file.written, false) }} / {{ bytes(file.total, false) }}</small></template>
                <progress v-else-if="busy && ['verifying', 'loading'].includes(file.phase)" :aria-labelledby="`file-${i}`" />
              </li>
            </ul>
          </div>
        </section>
      </div>
    </main>
  </div>
</template>
