import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { mockIPC } from '@tauri-apps/api/mocks';
import { createRenderer } from 'vue';
import { compileScript, parse } from 'vue/compiler-sfc';
import { languages } from '../src/language.js';
import {
  hermesMessages,
  hermesErrorText,
  hermesInstallPhaseText,
  hermesStatusLabel,
  installPhases,
  normalizeHermesFault,
} from '../src/hermes-language.js';

const phases = ['preparing', 'downloading_installer', 'installing_cli', 'building_desktop', 'verifying_desktop'];

const faultCodes = [
  'hermes_requires_no_key', 'hermes_endpoint_conflict', 'hermes_cli_unavailable',
  'hermes_install_failed', 'hermes_open_failed', 'hermes_connect_failed',
  'hermes_model_unavailable', 'hermes_not_installed', 'hermes_unavailable', 'busy',
  'hermes_unsupported', 'hermes_elevated', 'hermes_installer_verify_failed',
  'hermes_install_existing_data', 'hermes_config_failed',
  'hermes_default_failed', 'hermes_onboarding_failed',
];

test('Hermes handoff and installation guidance is available in all supported languages', () => {
  const keys = [
    'use', 'connect', 'install', 'steps', 'port', 'auth', 'noAuth',
    'url', 'model', 'context', 'loading', 'retry', 'copy', 'copied', 'copyFailed',
    'unavailable', 'close', 'cancel', 'checking', 'statusUnknown',
    'installConsent', 'installConsentConfirm', 'installed', 'keepOpen', 'manual',
    'connecting', 'connected', 'connectedDetail', 'connectConsent', 'connectConsentConfirm',
    'refresh', 'elapsed', 'installedWithoutShortcut',
    ...phases, ...faultCodes,
  ];
  assert.deepEqual(Object.keys(hermesMessages).sort(), [...languages].sort());
  for (const language of languages) {
    assert.deepEqual(Object.keys(hermesMessages[language]).sort(), [...new Set(keys)].sort());
    for (const key of keys) assert.ok(hermesMessages[language][key].trim(), `${language}: ${key}`);
  }
});

test('install progress phase labels exist and translate in every language', () => {
  assert.deepEqual([...installPhases], phases);
  for (const language of languages) {
    for (const phase of phases) {
      const text = hermesInstallPhaseText(language, phase);
      assert.ok(text.trim(), `${language}: ${phase}`);
      assert.equal(text, hermesMessages[language][phase]);
    }
    // The opening_desktop phase is gone; it must not reappear as a label.
    assert.ok(!('opening_desktop' in hermesMessages[language]));
  }
  // Unknown or missing phases must never leak raw backend strings or change the shown stage.
  assert.ok(hermesInstallPhaseText('en', 'weird_phase').trim());
  assert.equal(hermesInstallPhaseText('en', 'weird_phase'), hermesInstallPhaseText('en', ''));
  assert.ok(hermesInstallPhaseText('xx', phases[0]).trim());
  assert.equal(hermesInstallPhaseText('xx', phases[0]), hermesMessages.en[phases[0]]);
  assert.ok(hermesInstallPhaseText('en', '').trim());
  assert.ok(hermesInstallPhaseText('en', 'opening_desktop').trim());
});

test('button label follows install status across all languages', () => {
  for (const language of languages) {
    // Both CLI and desktop present: offer the connect flow.
    assert.equal(hermesStatusLabel(language, { desktop: true, cli: true }), hermesMessages[language].connect);
    // Desktop app missing (CLI may or may not be present): offer install.
    assert.equal(hermesStatusLabel(language, { desktop: false, cli: true }), hermesMessages[language].install);
    // Neither component: still the install offer.
    assert.equal(hermesStatusLabel(language, { desktop: false, cli: false }), hermesMessages[language].install);
    // A detected desktop still offers the handoff, but the dialog explains the missing CLI.
    assert.equal(hermesStatusLabel(language, { desktop: true, cli: false }), hermesMessages[language].connect);
    // Unknown or probing state falls back to the neutral handoff label.
    assert.equal(hermesStatusLabel(language, null), hermesMessages[language].use);
    assert.equal(hermesStatusLabel(language, {}), hermesMessages[language].use);
  }
});

test('Hermes fault codes translate safely with actionable guidance in every language', () => {
  for (const language of languages) {
    for (const code of faultCodes) {
      assert.equal(hermesErrorText(language, code), hermesMessages[language][code]);
    }
  }
});

test('unknown and malformed faults fall back to a generic translated message', () => {
  for (const language of languages) {
    assert.equal(hermesErrorText(language, 'some_other_code'), hermesErrorText(language, ''));
    assert.equal(hermesErrorText(language, undefined), hermesErrorText(language, 'internal'));
    assert.equal(hermesErrorText('xx', 'hermes_cli_unavailable'), hermesErrorText('en', 'hermes_cli_unavailable'));
  }
  // Fault objects are normalized by code only; detail text never reaches the UI.
  assert.equal(normalizeHermesFault({ code: 'hermes_cli_unavailable', detail: 'C:\\secret\\path' }), 'hermes_cli_unavailable');
  assert.equal(normalizeHermesFault({ code: 'weird' }), 'hermes_unavailable');
  assert.equal(normalizeHermesFault('a string error'), 'hermes_unavailable');
  assert.equal(normalizeHermesFault(null), 'hermes_unavailable');
  assert.equal(normalizeHermesFault(undefined), 'hermes_unavailable');
});

// Compile the real component; replace the browser host and Tauri IPC only.
const filename = 'HermesHandoff.vue';
const source = readFileSync(new URL(`../src/${filename}`, import.meta.url), 'utf8');
const { content } = compileScript(parse(source, { filename }).descriptor, { id: 'hermes-test', inlineTemplate: true });
const moduleSource = content.replace(/(from ['"])(vue|@tauri-apps\/api\/core|\.\/hermes-language(?:\.js)?)(['"])/g,
  (_, start, path, end) => `${start}${import.meta.resolve(path.startsWith('.') ? '../src/hermes-language.js' : path)}${end}`);
const { default: Handoff } = await import(`data:text/javascript;base64,${Buffer.from(moduleSource).toString('base64')}`);

const flush = () => new Promise(resolve => setImmediate(resolve));
const elapsedText = (seconds, locale = 'en') =>
  `${hermesMessages[locale].elapsed} ${new Intl.NumberFormat(locale, { maximumFractionDigits: 0 }).format(seconds)}`;
const phaseText = (phase, locale = 'en') => hermesMessages[locale][phase];
function mountHandoff(t, respond) {
  const calls = [];
  globalThis.window = { crypto: globalThis.crypto };
  mockIPC((command, args) => {
    calls.push(command);
    return respond(command, args);
  });
  const node = (tag, text = '') => ({ tag, text, props: {}, children: [], open: false, showModal() { this.open = true; }, focus() {} });
  const root = node('root');
  const detach = child => {
    const siblings = child.parent?.children;
    if (siblings) siblings.splice(siblings.indexOf(child), 1);
    child.parent = null;
  };
  const app = createRenderer({
    createElement: tag => node(tag),
    createText: value => node('#text', value),
    createComment: () => node('#comment'),
    setText: (child, value) => { child.text = value; },
    setElementText: (child, value) => { child.text = value; child.children = []; },
    insert(child, parent, anchor) {
      detach(child);
      child.parent = parent;
      parent.children.splice(anchor ? parent.children.indexOf(anchor) : parent.children.length, 0, child);
    },
    remove: detach,
    parentNode: child => child.parent,
    nextSibling: child => child.parent?.children[child.parent.children.indexOf(child) + 1] ?? null,
    patchProp: (child, key, _, value) => { child.props[key] = value; },
  }).createApp(Handoff, { pid: 42, locale: 'en' });
  app.mount(root);
  t.after(() => { app.unmount(); delete globalThis.window; });
  const text = child => (child.text ?? '') + child.children.map(text).join('');
  const walk = function* (child) { yield child; for (const sub of child.children) yield* walk(sub); };
  const dialog = () => [...walk(root)].find(child => child.tag === 'dialog');
  const button = label => [...walk(root)].find(child => child.tag === 'button' && text(child) === label);
  const click = label => {
    const child = button(label);
    assert.ok(child, `Missing button: ${label}`);
    assert.ok(!child.props.disabled && child.props['aria-disabled'] !== 'true', `Disabled button: ${label}`);
    return child.props.onClick();
  };
  const list = className => [...walk(dialog())].find(child => child.props.class === className);
  const itemText = className => (list(className)?.children ?? []).filter(child => child.tag === 'li').map(text);
  const activity = () => list('hermes-install-activity');
  return { calls, dialog, button, click, dialogText: () => text(dialog()), text, list, itemText, activity };
}

test('install shows its ordered phases and elapsed time without redundant details', async (t) => {
  let install, progress, index = 0;
  let desktop = false;
  const ui = mountHandoff(t, (command, args) => {
    if (command === 'hermes_status') return { desktop, cli: desktop };
    if (command === 'hermes_connection') return { key_required: false };
    assert.equal(command, 'hermes_install');
    progress = args.progress;
    return new Promise(resolve => { install = resolve; });
  });
  await flush();
  ui.click(hermesMessages.en.install);
  await flush();
  const pending = ui.click(hermesMessages.en.installConsentConfirm);
  await flush();
  assert.deepEqual(ui.itemText('hermes-install-phases'), phases.map(phase => phaseText(phase)));
  assert.ok(ui.dialogText().includes(elapsedText(0)));
  for (const phase of phases) {
    window.__TAURI_INTERNALS__.runCallback(progress.id, { index: index++, message: phase });
    await flush();
    assert.deepEqual(ui.itemText('hermes-install-phases'), phases.map(phase => phaseText(phase)));
    const current = ui.list('hermes-install-phases').children.find(child => child.props['aria-current'] === 'step');
    assert.equal(ui.text(current), phaseText(phase));
  }
  // Ignore old detail messages as well as any unexpected raw text.
  for (const detail of ['detail:prerequisites', 'raw log line']) {
    window.__TAURI_INTERNALS__.runCallback(progress.id, { index: index++, message: detail });
    await flush();
  }
  const activity = ui.activity();
  const installingText = ui.dialogText();
  desktop = true;
  install(null);
  await pending;
  await flush();
  assert.equal(Boolean(activity), false);
  assert.ok(!installingText.includes('Checking prerequisites'));
  assert.ok(!installingText.includes('raw log line'));
  assert.ok(ui.button(hermesMessages.en.connect));
  assert.equal(ui.calls.filter(name => name === 'hermes_status').length, 2);
  assert.ok(!ui.calls.includes('hermes_connect'));
});

test('a desktop shortcut failure is reported without blocking Connect', async (t) => {
  let desktop = false;
  const ui = mountHandoff(t, (command) => {
    if (command === 'hermes_status') return { desktop, cli: desktop };
    if (command === 'hermes_connection') return { key_required: false };
    assert.equal(command, 'hermes_install');
    desktop = true;
    return { shortcut_failed: true };
  });
  await flush();
  ui.click(hermesMessages.en.install);
  await flush();
  await ui.click(hermesMessages.en.installConsentConfirm);
  await flush();
  assert.match(ui.dialogText(), /could not create the desktop shortcut/i);
  assert.ok(ui.button(hermesMessages.en.connect));
  assert.equal(ui.button(hermesMessages.en.connectConsentConfirm)?.props.disabled, false);
  assert.ok(!ui.calls.includes('hermes_connect'));
});

test('unknown install phases do not change the visible stage', async (t) => {
  let install, progress, index = 0;
  const ui = mountHandoff(t, (command, args) => {
    if (command === 'hermes_status') return { desktop: false, cli: false };
    if (command === 'hermes_connection') return { key_required: false };
    assert.equal(command, 'hermes_install');
    progress = args.progress;
    return new Promise(resolve => { install = resolve; });
  });
  await flush();
  ui.click(hermesMessages.en.install);
  await flush();
  const pending = ui.click(hermesMessages.en.installConsentConfirm);
  await flush();
  const before = ui.itemText('hermes-install-phases');
  for (const message of ['opening_desktop', 'weird_phase', 'detail:unknown']) {
    window.__TAURI_INTERNALS__.runCallback(progress.id, { index: index++, message });
    await flush();
  }
  assert.deepEqual(ui.itemText('hermes-install-phases'), before);
  assert.deepEqual(ui.itemText('hermes-install-activity'), []);
  install(null);
  await pending;
});

test('connect consent explains the new-chat default and optional onboarding failure', async (t) => {
  const ui = mountHandoff(t, (command, args) => {
    if (command === 'hermes_status') return { desktop: true, cli: true };
    assert.deepEqual(args, { pid: 42 });
    if (command === 'hermes_connection') return { key_required: false };
    assert.equal(command, 'hermes_connect');
    return { opened: true, onboarding_failed: true };
  });
  await flush();
  ui.click(hermesMessages.en.connect);
  await flush();
  const consent = hermesMessages.en.connectConsent;
  assert.ok(ui.dialogText().includes(consent));
  assert.ok(consent.includes('new chat') || consent.includes('New chat') || /new chat/i.test(consent));
  assert.ok(!ui.calls.includes('hermes_connect'));
  await ui.click(hermesMessages.en.connectConsentConfirm);
  await flush();
  assert.ok(ui.dialogText().includes(hermesMessages.en.connected));
  assert.ok(ui.dialogText().includes(hermesMessages.en.hermes_onboarding_failed));
  assert.ok(ui.dialogText().includes(hermesMessages.en.port));
  assert.ok(!ui.button(hermesMessages.en.connectConsentConfirm));
});

test('a failed default-model write blocks the follow-up open and explains manual setup', async (t) => {
  const ui = mountHandoff(t, command => {
    if (command === 'hermes_status') return { desktop: true, cli: true };
    if (command === 'hermes_connection') return { key_required: false };
    assert.equal(command, 'hermes_connect');
    return { opened: false, onboarding_failed: false, error: 'hermes_default_failed' };
  });
  await flush();
  ui.click(hermesMessages.en.connect);
  await flush();
  await ui.click(hermesMessages.en.connectConsentConfirm);
  await flush();
  assert.ok(ui.dialogText().includes(hermesMessages.en.hermes_default_failed));
  assert.ok(ui.dialogText().includes(hermesMessages.en.manual));
  assert.ok(!ui.dialogText().includes(hermesMessages.en.connected));
});

test('connect sends the PID and reports the saved connection if opening fails', async (t) => {
  const ui = mountHandoff(t, command => {
    if (command === 'hermes_status') return { desktop: true, cli: true };
    if (command === 'hermes_connection') return { key_required: false };
    assert.equal(command, 'hermes_connect');
    return { opened: false, onboarding_failed: false };
  });
  await flush();
  ui.click(hermesMessages.en.connect);
  await flush();
  assert.ok(!ui.calls.includes('hermes_connect'));
  await ui.click(hermesMessages.en.connectConsentConfirm);
  await flush();
  assert.ok(ui.dialogText().includes(hermesMessages.en.connected));
  assert.ok(ui.dialogText().includes(hermesMessages.en.hermes_open_failed));
  assert.ok(!ui.button(hermesMessages.en.connectConsentConfirm));
});

test('key-required metadata blocks automation and leaves manual setup available', async (t) => {
  const ui = mountHandoff(t, command => {
    if (command === 'hermes_status') return { desktop: true, cli: true };
    assert.equal(command, 'hermes_connection');
    return { key_required: true, base_url: 'http://127.0.0.1:1234/v1', model: 'fixture' };
  });
  await flush();
  ui.click(hermesMessages.en.connect);
  await flush();
  assert.ok(ui.dialogText().includes(hermesMessages.en.hermes_requires_no_key));
  const confirm = ui.button(hermesMessages.en.connectConsentConfirm);
  assert.ok(!confirm || confirm.props.disabled || confirm.props['aria-disabled'] === 'true');
  assert.ok(ui.dialogText().includes(hermesMessages.en.manual));
});

test('cancel rechecks status without installing, even if the initial check failed', async (t) => {
  let desktop = false;
  const ui = mountHandoff(t, command => {
    assert.equal(command, 'hermes_status');
    if (!desktop) throw { code: 'hermes_status_failed', detail: 'private/installation/path' };
    return { desktop, cli: true };
  });
  await flush();
  ui.click(hermesMessages.en.use);
  assert.ok(ui.dialogText().includes(hermesMessages.en.statusUnknown));
  assert.ok(!ui.dialogText().includes('private/installation/path'));
  desktop = true;
  const modal = ui.dialog();
  modal.open = false;
  modal.props.onClose();
  await flush();
  assert.ok(ui.button(hermesMessages.en.connect));
  assert.deepEqual(ui.calls, ['hermes_status', 'hermes_status']);
});

test('an install fault rechecks status and manual refresh detects an external install', async (t) => {
  let desktop = false;
  let rejectInstall;
  const ui = mountHandoff(t, command => {
    if (command === 'hermes_status') return { desktop, cli: false };
    if (command === 'hermes_connection') return { key_required: false };
    assert.equal(command, 'hermes_install');
    return new Promise((_, reject) => { rejectInstall = reject; });
  });
  await flush();
  ui.click(hermesMessages.en.install);
  const confirm = ui.button(hermesMessages.en.installConsentConfirm).props.onClick;
  const pending = confirm();
  void confirm(); // Two clicks in the same render cycle still start one install.
  rejectInstall({ code: 'hermes_desktop_build_failed', detail: 'private/install.log' });
  await pending;
  await flush();
  assert.deepEqual(ui.calls, ['hermes_status', 'hermes_install', 'hermes_status']);
  assert.ok(ui.dialogText().includes(hermesMessages.en.hermes_install_failed));
  assert.ok(!ui.dialogText().includes('private/install.log'));
  desktop = true;
  await ui.click(hermesMessages.en.refresh);
  await flush();
  assert.ok(ui.button(hermesMessages.en.connect));
  assert.ok(ui.dialogText().includes(hermesMessages.en.hermes_cli_unavailable));
  assert.ok(!ui.button(hermesMessages.en.connectConsentConfirm));
});
