<script setup>
import { computed } from 'vue';
import { formatBytes } from './model-list';

const props = defineProps({ t: Function, locale: String, info: Object, active: Object, service: Object, busy: String, lost: Boolean, sample: Object, sampleFailed: Boolean, checkedAt: Number });
const ramTotal = computed(() => props.sample?.ram_total ?? props.info?.ram_total);
const ramAvailable = computed(() => props.sampleFailed ? null : props.sample?.ram_available ?? props.info?.ram_available);
const ramUsed = computed(() => ramTotal.value == null || ramAvailable.value == null ? null : Math.max(0, ramTotal.value - ramAvailable.value));
const gpus = computed(() => props.sample?.gpus ?? props.info?.gpus ?? []);
const unavailable = () => props.t('monitor_unknown');
const bytes = value => value == null ? unavailable() : formatBytes(value, props.locale, false);
const number = value => value == null ? unavailable() : new Intl.NumberFormat(props.locale).format(value);
const time = computed(() => props.checkedAt == null ? unavailable() : new Intl.DateTimeFormat(props.locale, { timeStyle: 'medium' }).format(props.checkedAt));
const status = computed(() => {
  if (props.busy === 'starting') return 'loading';
  if (props.busy === 'stopping') return 'stopping';
  if (!props.active) return props.lost ? 'monitor_exited' : 'offline';
  if (props.service?.reachable === false) return 'monitor_unresponsive';
  if (props.service?.busy_slots == null) return 'online';
  return props.service.busy_slots > 0 ? 'monitor_working' : 'monitor_idle';
});
</script>

<template>
  <div class="dashboard">
    <section class="panel" aria-labelledby="service-title">
      <div class="heading service-heading">
        <h2 id="service-title">llama.cpp</h2>
        <span class="state" :class="{ online: active && service?.reachable, warning: lost || service?.reachable === false }"><span class="dot" aria-hidden="true"/>{{ t(status) }}</span>
      </div>
      <dl v-if="active" class="service-grid">
        <div><dt>{{ t('model') }}</dt><dd>{{ active.model }} · {{ active.variant }}</dd></div>
        <div><dt>{{ t('backend') }} / PID</dt><dd>{{ t(active.backend) }} / {{ number(active.pid) }}</dd></div>
        <div><dt>{{ t('slot_context') }}</dt><dd>{{ number(service?.context_per_slot) }}<template v-if="service?.context_per_slot != null"> tokens</template></dd></div>
        <div><dt>{{ t('busy_slots') }}</dt><dd>{{ number(service?.busy_slots) }} / {{ number(service?.total_slots) }}</dd></div>
        <div><dt>{{ t('api_endpoint') }}</dt><dd><code>{{ active.endpoint }}/v1</code></dd></div>
        <div><dt>{{ t('api_auth') }}</dt><dd>{{ t(active.key_enabled ? service?.verified ? 'api_verified' : 'api_unverified' : 'api_unauthenticated') }}</dd></div>
      </dl>
      <details v-if="active && (service?.vision != null || service?.reasoning != null || service?.temperature != null)">
        <summary>{{ t('service_details') }}</summary>
        <dl class="service-grid">
          <div v-if="service.vision != null"><dt>{{ t('vision_input') }}</dt><dd>{{ t(service.vision ? 'vision_available' : 'vision_unavailable') }}</dd></div>
          <div v-if="service.reasoning != null"><dt>{{ t('reasoning_default') }}</dt><dd>{{ service.reasoning }}</dd></div>
          <div v-if="service.temperature != null"><dt>{{ t('temperature_default') }}</dt><dd>{{ number(service.temperature) }}</dd></div>
        </dl>
      </details>
      <p v-if="!active && !busy" class="hint">{{ t(lost ? 'exited' : 'monitor_no_service') }}</p>
    </section>
    <section class="panel hardware" aria-labelledby="hardware-title">
      <h2 id="hardware-title">{{ t('hardware') }}</h2>
      <dl class="ram-grid">
        <div><dt>{{ t('ram_used') }}</dt><dd>{{ bytes(ramUsed) }}</dd></div>
        <div><dt>{{ t('ram_free') }}</dt><dd>{{ bytes(ramAvailable) }}</dd></div>
        <div><dt>{{ t('ram_total') }}</dt><dd>{{ bytes(ramTotal) }}</dd></div>
      </dl>
      <table v-if="gpus.length" class="gpu-table">
        <thead><tr><th scope="col">GPU</th><th scope="col">{{ t('gpu_load') }}</th><th scope="col">{{ t('gpu_memory_used') }}</th><th scope="col">{{ t('gpu_temperature') }}</th></tr></thead>
        <tbody>
          <tr v-for="(gpu, index) in gpus" :key="index">
            <th scope="row">{{ gpu.name }}</th>
            <td>{{ !sampleFailed && gpu.utilization != null ? new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 1 }).format(gpu.utilization / 100) : unavailable() }}</td>
            <td><template v-if="gpu.memory === 'dedicated'">{{ bytes(sampleFailed ? null : gpu.used) }} / {{ bytes(gpu.capacity) }}<small>{{ t('dedicated') }}</small></template>
                <template v-else-if="gpu.memory === 'unified'">{{ bytes(sampleFailed ? null : gpu.used) }} / {{ bytes(gpu.capacity) }}<small>{{ t('shared_limit') }}</small></template>
                <template v-else>{{ unavailable() }}</template></td>
            <td>{{ !sampleFailed && gpu.temperature != null ? `${number(gpu.temperature)} °C` : unavailable() }}</td>
          </tr>
        </tbody>
      </table>
      <p v-else class="hint">{{ t('monitor_unknown') }}</p>
      <small v-if="gpus.some(gpu => gpu.memory === 'unified')" class="hint">{{ t('shared_hint') }}</small>
    </section>
    <section v-if="info" class="panel location">
      <h2>{{ t('folder') }}</h2><p>{{ info.root }}</p><small>{{ t(`catalog_${info.catalog_source}`) }} · llama.cpp {{ info.build }}</small>
    </section>
    <p class="monitor-note">{{ t('monitor_last') }}：{{ time }} · {{ t(sampleFailed ? 'monitor_failed' : 'monitor_read_only') }}</p>
  </div>
</template>
