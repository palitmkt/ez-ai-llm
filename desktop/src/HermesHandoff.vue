<script setup>
import { computed, nextTick, onMounted, onUnmounted, ref, useId } from 'vue';
import { Channel, invoke } from '@tauri-apps/api/core';
import {
  hermesMessages, hermesErrorText, hermesInstallPhaseText,
  hermesStatusLabel, installPhases, normalizeHermesFault,
} from './hermes-language.js';

const props = defineProps({ pid: Number, locale: String, disabled: Boolean });
const m = computed(() => Object.hasOwn(hermesMessages, props.locale) ? hermesMessages[props.locale] : hermesMessages.en);
const id = useId();
const dialog = ref(null), dismissButton = ref(null);
const status = ref(null), checking = ref(false);
const action = ref(''), phase = ref('preparing'), notice = ref(''), error = ref('');
const now = ref(0);
let timer = null;
let startedAt = Date.now();
const connected = ref(null);
const details = ref(null), loading = ref(false), connectionFailed = ref(false), copyStatus = ref('');
const busy = computed(() => checking.value || !!action.value);
const installing = computed(() => action.value === 'install');
const label = computed(() => hermesStatusLabel(props.locale, status.value));
const keyRequired = computed(() => details.value?.key_required === true || error.value === 'hermes_requires_no_key');
const canInstall = computed(() => status.value?.desktop === false && !busy.value && !props.disabled);
const canAutomate = computed(() => status.value?.desktop && status.value.cli);
const canConnect = computed(() => canAutomate.value
  && details.value?.key_required === false && !keyRequired.value && !connected.value && !busy.value && !props.disabled);
const elapsed = computed(() => Math.max(0, Math.round((now.value - startedAt) / 1000)));
const elapsedText = computed(() =>
  `${m.value.elapsed} ${new Intl.NumberFormat(props.locale, { maximumFractionDigits: 0 }).format(elapsed.value)}`);
const feedback = computed(() => {
  if (checking.value) return m.value.checking;
  if (installing.value) return hermesInstallPhaseText(props.locale, phase.value);
  if (action.value === 'connect') return m.value.connecting;
  if (connected.value) return `${m.value.connected} ${m.value.connectedDetail}`;
  return notice.value ? m.value[notice.value] : '';
});

async function refreshStatus() {
  if (checking.value) return;
  checking.value = true;
  try {
    const result = await invoke('hermes_status');
    status.value = typeof result?.desktop === 'boolean' && typeof result?.cli === 'boolean' ? result : null;
  } catch { status.value = null; }
  finally { checking.value = false; }
}
onMounted(refreshStatus);
onUnmounted(() => { if (timer) clearInterval(timer); });

async function refresh() {
  if (busy.value || props.disabled) return;
  if (!keyRequired.value) error.value = '';
  notice.value = '';
  await refreshStatus();
  if (dialog.value?.open && canAutomate.value && !details.value) void readConnection();
}

async function readConnection() {
  if (loading.value || action.value || !dialog.value?.open) return;
  loading.value = true;
  connectionFailed.value = false;
  try {
    details.value = await invoke('hermes_connection', { pid: props.pid });
    connectionFailed.value = typeof details.value?.key_required !== 'boolean';
  } catch { connectionFailed.value = true; }
  finally { loading.value = false; }
}
function show() {
  if (props.disabled || busy.value || dialog.value.open) return;
  copyStatus.value = '';
  dialog.value.showModal();
  if (canAutomate.value && !connected.value && !details.value) void readConnection();
}
function handleClose() {
  // Dismissing consent never runs a mutating command. Recheck in case Hermes
  // was installed outside the launcher while the dialog was open.
  if (!busy.value) void refreshStatus();
}
function handleCancel(event) {
  // No native cancellation command exists once an action is confirmed.
  if (action.value) event.preventDefault();
}

function startAction(name) {
  action.value = name;
  error.value = '';
  notice.value = '';
  // The confirm button leaves the DOM while the command is running.
  void nextTick(() => dismissButton.value?.focus());
}

async function install() {
  if (!dialog.value?.open || !canInstall.value) return;
  startAction('install');
  phase.value = 'preparing';
  startedAt = Date.now();
  now.value = startedAt;
  timer = setInterval(() => { now.value = Date.now(); }, 1000);
  let progress;
  try {
    progress = new Channel();
    progress.onmessage = (message) => {
      if (installPhases.has(message)) phase.value = message;
    };
    const result = await invoke('hermes_install', { progress });
    notice.value = result?.shortcut_failed === true ? 'installedWithoutShortcut' : 'installed';
  } catch (fault) { error.value = normalizeHermesFault(fault, 'hermes_install_failed'); }
  finally {
    if (timer) { clearInterval(timer); timer = null; }
    if (progress) progress.onmessage = () => {};
    await refreshStatus();
    action.value = '';
  }
  if (canAutomate.value) void readConnection();
  if (status.value?.desktop === false && notice.value) {
    notice.value = '';
    error.value = 'hermes_desktop_missing';
  }
}

async function connect() {
  if (!dialog.value?.open || !canConnect.value) return;
  startAction('connect');
  try {
    const result = await invoke('hermes_connect', { pid: props.pid });
    if (result?.error) {
      error.value = normalizeHermesFault(result.error, 'hermes_connect_failed');
    } else {
      connected.value = result ?? {};
      if (connected.value.onboarding_failed === true) error.value = 'hermes_onboarding_failed';
    }
  } catch (fault) {
    error.value = normalizeHermesFault(fault, 'hermes_connect_failed');
    await refreshStatus();
  } finally { action.value = ''; }
}

async function copy(value) {
  copyStatus.value = '';
  try { await navigator.clipboard.writeText(value); copyStatus.value = 'copied'; }
  catch { copyStatus.value = 'copyFailed'; }
}
</script>

<template>
  <button id="hermes-handoff" type="button" aria-haspopup="dialog" :aria-disabled="disabled || busy" @click="show">
    {{ checking ? m.checking : label }}
  </button>
  <dialog ref="dialog" class="hermes-dialog" :aria-labelledby="`${id}-title`" @cancel="handleCancel" @close="handleClose">
    <h1 :id="`${id}-title`">{{ label }}</h1>
    <p v-if="!checking && !status && !connected" class="error" role="alert">{{ m.statusUnknown }}</p>
    <p v-if="!action && !connected && status?.desktop === false" :id="`${id}-consent`">{{ m.installConsent }}</p>
    <p v-if="!action && !connected && canAutomate && !keyRequired" :id="`${id}-consent`">{{ m.connectConsent }}</p>
    <p v-if="!action" class="hint">{{ m.port }}</p>
    <p role="status" :class="{ 'visually-hidden': !feedback }">{{ feedback }}</p>
    <div v-if="installing" class="hermes-progress" role="group" :aria-label="m.install">
      <ol class="hermes-install-phases">
        <li v-for="name in [...installPhases]" :key="name" :aria-current="name === phase ? 'step' : undefined">
          {{ hermesInstallPhaseText(locale, name) }}
        </li>
      </ol>
      <p class="hermes-elapsed" role="timer">{{ elapsedText }}</p>
    </div>
    <p v-if="action">{{ m.keepOpen }}</p>
    <p v-if="error || (!connected && (keyRequired || (status?.desktop && !status.cli))) || connected?.opened === false" class="error" role="alert">
      {{ hermesErrorText(locale, error || (keyRequired ? 'hermes_requires_no_key' : connected ? 'hermes_open_failed' : 'hermes_cli_unavailable')) }}
    </p>
    <details v-if="!action && !connected && status?.desktop !== false" class="hermes-install" @toggle="$event.target.open && !details && readConnection()">
      <summary>{{ m.manual }}</summary>
      <p v-if="loading && !canAutomate">{{ m.loading }}</p>
      <template v-else-if="connectionFailed && !canAutomate">
        <p role="alert">{{ m.unavailable }}</p>
        <button type="button" class="quiet" @click="readConnection">{{ m.retry }}</button>
      </template>
      <template v-else-if="details">
        <p>{{ m.steps }}</p>
        <div v-for="[field, value] in [['url', details.base_url], ['model', details.model]]" :key="field" class="hermes-field">
          <label :for="`${id}-${field}`">{{ m[field] }}<input :id="`${id}-${field}`" :value="value" readonly autocomplete="off" spellcheck="false" /></label>
          <button type="button" :aria-label="`${m.copy}: ${m[field]}`" @click="copy(value)">{{ m.copy }}</button>
        </div>
        <small role="status">{{ m[copyStatus] ?? '' }}</small>
        <p v-if="details.context_per_slot">{{ m.context }}: {{ new Intl.NumberFormat(locale).format(details.context_per_slot) }}</p>
        <p>{{ keyRequired ? m.auth : m.noAuth }}</p>
      </template>
    </details>
    <p v-if="!action && !connected && canAutomate && loading">{{ m.loading }}</p>
    <template v-if="!action && !connected && canAutomate && connectionFailed">
      <p role="alert">{{ m.unavailable }}</p>
      <button type="button" class="quiet" @click="readConnection">{{ m.retry }}</button>
    </template>
    <div v-if="!action && !connected" class="actions">
      <button v-if="status?.desktop === false" type="button" class="primary" :disabled="!canInstall" :aria-describedby="`${id}-consent`" @click="install">{{ m.installConsentConfirm }}</button>
      <button v-if="canAutomate && !keyRequired" type="button" class="primary" :disabled="!canConnect" :aria-describedby="`${id}-consent`" @click="connect">{{ m.connectConsentConfirm }}</button>
      <button type="button" :disabled="busy || disabled" @click="refresh">{{ m.refresh }}</button>
    </div>
    <form method="dialog" @submit="handleCancel">
      <button ref="dismissButton" autofocus :aria-disabled="!!action">{{ action || connected ? m.close : m.cancel }}</button>
    </form>
  </dialog>
</template>
