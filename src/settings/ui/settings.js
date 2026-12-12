'use strict';

const byId = (id) => document.getElementById(id);
const root = byId('settings');
const content = byId('content');
const pages = [...content.querySelectorAll('.page')];
const nav = [...document.querySelectorAll('nav [data-page]')];
const dialog = byId('dialog');
const dialogBody = byId('dialog-body');
const dialogError = byId('dialog-error');
const dialogSubmit = byId('dialog-submit');
const bridge = window.chrome.webview;
let sceneId, state, setup = false, onboarding = false, visited = 'scenes';
let pending, pendingFocus, requestedPage, sequence = 0, commitDialog;
let invalidLauncher = false;
const editedVariants = new Map();

const iconPaths = {
  layers: 'M12 2 2 7l10 5 10-5-10-5ZM2 12l10 5 10-5M2 17l10 5 10-5',
  panel: 'M3 4h18v16H3zM3 9h18m-14-2h.01m3 0h.01',
  monitor: 'M3 4h18v12H3zM8 21h8m-4-5v5',
  keyboard: 'M2 6h20v12H2zM6 10h.01M10 10h.01m4 0h.01m4 0h.01M6 14h.01M10 14h4m4 0h.01',
  archive: 'M3 4h18v4H3zM5 8v12h14V8m-10 4h6',
  plus: 'M12 5v14M5 12h14',
  down: 'm6 9 6 6 6-6',
  check: 'm5 12 4 4L19 6',
  sliders: 'M4 5h8m4 0h4M4 12h3m4 0h9M4 19h11m4 0h1M12 3v4m-5 3v4m8 3v4',
  eye: 'M2 12c5-8 15-8 20 0-5 8-15 8-20 0Zm13 0a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z',
  refresh: 'M20 11a8 8 0 1 0-2.1 6.4M20 5v6h-6',
  restore: 'M3 8h4V4M3 8a9 9 0 1 1-.2 7M12 7v5l4 2',
  code: 'm8 6-6 6 6 6m8-12 6 6-6 6m-3-15-2 18',
  globe: 'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0ZM3 12h18m-9-9c5 5 5 13 0 18m0-18c-5 5-5 13 0 18',
  chart: 'M3 3v18h18M7 14l4-4 3 2 6-7',
  terminal: 'M3 4h18v16H3zm4 5 3 3-3 3m6 0h4',
  folder: 'M2 6h8l2 3h10v11H2z',
  file: 'M5 3h9l5 5v13H5zM14 3v6h5',
  mail: 'M3 5h18v14H3zm0 1 9 7 9-7',
  chat: 'M3 4h18v13H9l-6 4z',
  star: 'm12 3 2.8 5.6 6.2.9-4.5 4.4 1 6.2-5.5-2.9-5.5 2.9 1-6.2L3 9.5l6.2-.9z',
  grip: 'M9 7h.01m6 0h.01M9 12h.01m6 0h.01M9 17h.01m6 0h.01',
  more: 'M5 12h.01m7 0h.01m7 0h.01',
  search: 'M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16Zm10 2-4.35-4.35',
  close: 'M18 6 6 18M6 6l12 12',
  sparkle: 'm12 3 1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9L12 3Z',
  upload: 'M12 15V4m0 0-4 4m4-4 4 4M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2',
  download: 'M12 4v11m0 0-4-4m4 4 4-4M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2',
};

const searchIndex = [
  { page: 'scenes', pageLabel: 'シーン', block: 'scenes-select', title: 'シーンの作成・選択', keywords: 'シーン 作成 追加 名前 作業 切替' },
  { page: 'scenes', pageLabel: 'シーン', block: 'scene-target', title: 'シーンごとに切り替える画面', keywords: 'シーン 画面 モニター ディスプレイ 対象 切替' },
  { page: 'scenes', pageLabel: 'シーン', block: 'scene-variants', title: 'ウィンドウ構成と登録アプリ', keywords: '構成 バリアント ウィンドウ デスクトップ 追加 共通 切替の影響 プレビュー' },
  { page: 'scenes', pageLabel: 'シーン', block: 'scene-icon', title: 'シーンアイコンを選ぶ', keywords: 'アイコン 代表アプリ ウィンドウ 自動 共通' },
  { page: 'scenes', pageLabel: 'シーン', block: 'all-bindings', details: 'binding-details', title: '登録済みウィンドウを管理', keywords: '登録済み ウィンドウ 管理 共有 再起動 ルール 候補 常時表示' },
  { page: 'launcher', pageLabel: 'ランチャー', block: 'launcher-triggers', title: '固定バー・Ctrl の 2 回押し', keywords: '固定バー ctrl 二度押し 2回 呼び出し カーソル トレイ' },
  { page: 'launcher', pageLabel: 'ランチャー', block: 'launcher-monitors', title: '固定バーを表示する画面', keywords: '固定バー 画面 モニター マルチバー 複数 表示モード' },
  { page: 'launcher', pageLabel: 'ランチャー', block: 'launcher-appearance', title: '固定バーの向き・開く位置', keywords: '横向き 縦向き 向き ポップアップ カーソル 位置 プレビュー 外観' },
  { page: 'launcher', pageLabel: 'ランチャー', block: 'launcher-transparency', title: '固定バーの透過度', keywords: '透明度 半透明 背景 不透明度' },
  { page: 'launcher', pageLabel: 'ランチャー · サイズ・挙動', block: 'launcher-advanced', details: 'launcher-details', title: '固定バーの詳細設定', keywords: 'ボタン 大きさ サイズ つまみ 最大件数 手前 最前面 吸着 スナップ ホイール 一巡 位置 初期化 リセット' },
  { page: 'behavior', pageLabel: 'ウィンドウの動作', block: 'behavior-monitors', title: '切り替える画面の共通設定', keywords: '共通 画面 モニター 接続 確認 対象 選び方' },
  { page: 'behavior', pageLabel: 'ウィンドウの動作', block: 'behavior-options', title: '最小化復元・フォーカス・自動起動', keywords: '最小化 再表示 入力 フォーカス 自動起動 サインイン windows スタートアップ' },
  { page: 'shortcuts', pageLabel: 'ショートカット', block: 'shortcuts-hotkeys', title: 'シーンを切り替えるキー', keywords: 'ホットキー キーボード ショートカット グローバル 切替キー' },
  { page: 'shortcuts', pageLabel: 'ショートカット', block: 'shortcuts-items', title: 'ランチャーから開く項目', keywords: 'フォルダー ファイル サイト url ショートカット 追加 編集' },
  { page: 'backup', pageLabel: 'バックアップ・復旧', block: 'backup-recovery', title: 'ウィンドウを復元', keywords: '復元 復旧 最小化 リカバリー 元に戻す' },
  { page: 'backup', pageLabel: 'バックアップ・復旧', block: 'backup-transfer', title: '設定の書き出し・読み込み', keywords: 'エクスポート インポート 書き出す 読み込む バックアップ 引き継ぎ 保存先 フォルダ' },
  { page: 'backup', pageLabel: 'バックアップ・復旧', block: 'backup-logs', details: 'log-details', title: '診断ログの詳細記録', keywords: '診断 ログ ウィンドウ名 省略 詳細 デバッグ' },
];

function icon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  const path = document.createElementNS(svg.namespaceURI, 'path');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '1.65');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  path.setAttribute('d', iconPaths[name] || iconPaths.layers);
  svg.append(path);
  return svg;
}

function el(tag, className, ...children) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  node.append(...children.filter((item) => item != null));
  return node;
}

function button(label, action, { css = '', glyph, edit = false, disabled = false, aria, focus } = {}) {
  const btn = el('button', css, glyph ? icon(glyph) : null, label);
  btn.type = 'button';
  btn.addEventListener('click', action);
  btn.disabled = disabled || (edit && state?.read_only);
  if (edit) btn.dataset.edit = '';
  if (aria) btn.setAttribute('aria-label', aria);
  if (focus) btn.dataset.focus = focus;
  return btn;
}

function field(label, control, hint) {
  const wrapped = control instanceof HTMLSelectElement
    ? el('span', 'select-wrap', control, el('span', 'select-chevron', icon('down')))
    : control;
  return el('label', 'field', el('span', 'field-label', label), wrapped, hint ? el('small', '', hint) : null);
}
function input(value = '', name = '') {
  const node = el('input');
  node.type = 'text';
  node.name = name;
  node.value = value;
  return node;
}
function check(label, checked, detail, type = 'checkbox') {
  const box = el('input');
  box.type = type;
  box.checked = checked;
  const text = el('span', 'identity', el('strong', '', label), detail ? el('small', '', detail) : null);
  return [el('label', 'choice', box, text), box];
}
function select(items, value) {
  const node = el('select');
  setOptions(node, items, value);
  return node;
}
function setOptions(node, items, value) {
  node.replaceChildren(...items.map(([id, name]) => new Option(name, id)));
  node.value = value;
}
function badge(name, variant = '') {
  return el('span', 'icon-box' + (variant ? ' ' + variant : ''), icon(name));
}
function sceneIconPreview(scene, variantId) {
  return variantId ? scene.app_icon_previews.variants[variantId] : scene.app_icon_previews.common;
}
function sceneArtwork(scene, variantId = scene.preferred_variant, onFallback) {
  const fallback = () => icon(scene.icon);
  const index = sceneIconPreview(scene, variantId)?.index;
  if (index == null) return fallback();
  const image = el('img', 'scene-artwork');
  image.alt = '';
  image.addEventListener('error', () => {
    if (!image.isConnected) return;
    image.replaceWith(fallback());
    onFallback?.();
  }, { once: true });
  image.src = '/app-icon/' + index + '?' + sequence;
  return image;
}
function appIcon(name) {
  if (/terminal/i.test(name)) return 'terminal';
  if (/code/i.test(name)) return 'code';
  if (/edge|chrome|firefox/i.test(name)) return 'globe';
  if (/explorer|エクスプローラー/i.test(name)) return 'folder';
  if (/outlook|mail/i.test(name)) return 'mail';
  return 'panel';
}
function rowIdentity(app, title, glyph = appIcon(app)) {
  return el('div', 'inline', badge(glyph, 'neutral'), el('span', 'identity',
    el('strong', '', app), title ? el('small', '', title) : null));
}

function request(action, values = {}) {
  if (pending) return Promise.reject(new Error('前の操作が完了するまでお待ちください。'));
  const id = ++sequence;
  return new Promise((resolve, reject) => {
    pending = { id, resolve, reject, focus: root.contains(document.activeElement) ? document.activeElement : null };
    root.setAttribute('aria-busy', 'true');
    root.inert = true;
    bridge.postMessage({ request_id: id, action, ...values });
  });
}

bridge.addEventListener('message', ({ data }) => {
  if (data.kind === 'close') { void closeSettings(); return; }
  if (data.kind === 'page') {
    if (state && !dialog.open) go(data.page);
    else if (!state) requestedPage = data.page;
    return;
  }
  if (data.kind === 'warning') { showMessage(data.message); return; }
  if (data.kind !== 'reply' || !pending || data.id !== pending.id) return;
  const { resolve, reject, focus } = pending;
  pending = undefined;
  root.setAttribute('aria-busy', 'false');
  root.inert = false;
  pendingFocus = focus?.dataset.focus || focus;
  focus?.focus({ preventScroll: true });
  if (!data.ok) { reject(new Error(data.error)); return; }
  if (data.state) state = data.state;
  resolve(data.extra);
});

function showMessage(text = '', info = false) {
  const message = byId('message');
  message.textContent = text;
  message.hidden = !text;
  message.toggleAttribute('data-info', info);
}
function showDialogError(text = '') {
  dialogError.textContent = text;
  dialogError.hidden = !text;
}
async function act(action, values, after) {
  try {
    if (pending) return;
    const extra = await request(action, values);
    after?.(extra);
    redraw();
  } catch (error) {
    showMessage(error.message);
  }
}

function go(page) {
  if (!state || !pages.some((node) => node.id === page)) return;
  if (visited !== page) {
    pages.forEach((node) => { node.hidden = node.id !== page; });
    nav.forEach((node) => {
      if (node.dataset.page === page) node.setAttribute('aria-current', 'page');
      else node.removeAttribute('aria-current');
    });
    content.scrollTop = 0;
    visited = page;
  }
  pendingFocus = undefined;
  redraw();
  byId(page + '-title').focus({ preventScroll: true });
}

function redraw() {
  if (!state) return;
  const focusKey = document.activeElement?.dataset.focus;
  sceneId = state.scenes.some((scene) => scene.id === sceneId) ? sceneId : state.scenes[0]?.id;
  renderNavBadges();
  // Offscreen pages are populated when opened, using the latest settings state.
  switch (visited) {
    case 'scenes': renderScenes(); break;
    case 'launcher': renderLauncher(); break;
    case 'behavior': renderBehavior(); break;
    case 'shortcuts': renderShortcuts(); break;
    case 'backup': byId('verbose').checked = state.verbose; break;
  }
  renderFooter();
  byId(visited).querySelectorAll('[data-edit]').forEach((node) => { node.disabled = state.read_only; });
  const restore = focusKey || pendingFocus;
  pendingFocus = undefined;
  if (restore && !dialog.open) {
    const control = typeof restore === 'string'
      ? [...root.querySelectorAll('[data-focus]')].find((node) => node.dataset.focus === restore) : restore;
    control?.focus({ preventScroll: true });
  }
}

function renderNavBadges() {
  const scenesBadge = byId('nav-badge-scenes');
  if (scenesBadge) {
    scenesBadge.textContent = String(state.scenes.length);
    scenesBadge.hidden = state.scenes.length === 0;
  }
  const launcherBadge = byId('nav-badge-launcher');
  if (launcherBadge) {
    const active = state.launcher.show_bar || state.launcher.ctrl_double_tap;
    launcherBadge.textContent = active ? '有効' : 'トレイ';
    launcherBadge.className = 'nav-badge ' + (active ? 'good' : 'warn');
    launcherBadge.hidden = false;
  }
  const shortcutsBadge = byId('nav-badge-shortcuts');
  if (shortcutsBadge) {
    const total = state.shortcuts.length + state.scenes.filter((s) => s.hotkey).length;
    shortcutsBadge.textContent = String(total);
    shortcutsBadge.hidden = total === 0;
  }
}

function renderFooter() {
  const dirty = state.dirty || invalidLauncher;
  const text = state.read_only ? '読み取り専用：新しいバージョンの設定です'
    : dirty ? '未保存の変更があります' : '保存済み';
  const status = byId('status');
  status.toggleAttribute('data-dirty', dirty);
  if (status.textContent !== text) status.textContent = text;
  byId('save').disabled = !dirty || state.read_only || invalidLauncher;
  byId('discard').disabled = !dirty || state.read_only;
}

function selected() { return state.scenes.find((scene) => scene.id === sceneId); }
function selectedVariant(scene) {
  return scene.variants.find((variant) => variant.id === editedVariants.get(scene.id))
    || scene.variants.find((variant) => variant.id === scene.preferred_variant);
}

function scopeLabel(target = state.target) {
  const { monitor_policy: policy, monitor_id: monitor } = target;
  if (policy === 'all_monitors') return 'すべての画面';
  if (policy === 'launcher_monitor') return '固定バーのある画面';
  if (!monitor) return '未設定';
  const display = state.monitors.find((m) => m.id === monitor);
  return display ? '画面 ' + display.number + ' だけ' : '未接続の画面';
}

function targetOptions(target) {
  const options = [['all_monitors', 'すべての画面'], ['launcher_monitor', '固定バーのある画面']];
  if (target?.monitor_policy === 'fixed' && !state.monitors.some((m) => m.id === target.monitor_id)) {
    options.push([targetOption(target), target.monitor_id ? '未接続の画面（現在の設定）' : '未設定']);
  }
  return options.concat(state.monitors.map((m) => ['fixed:' + m.id,
    '画面 ' + m.number + ' だけ' + (m.name ? ' — ' + m.name : '')]));
}

function targetOption(target) {
  if (!target) return 'inherit';
  return target.monitor_policy === 'fixed' ? 'fixed:' + (target.monitor_id || '') : target.monitor_policy;
}

function changeTarget(value, scene) {
  const monitor = value.startsWith('fixed:') ? value.slice(6) : null;
  if (monitor !== null && !state.monitors.some((m) => m.id === monitor)) return;
  const policy = monitor !== null ? 'fixed' : value === 'inherit' ? null : value;
  void act(scene ? 'scene_target' : 'target', { scene: scene?.id, policy, monitor });
}

const missingMonitor = '対象の画面が見つかりません。接続を確認するか、別の画面を選んでください。';

function outsideSceneTarget(scene, monitorId) {
  return (scene.target || state.target).monitor_policy !== 'all_monitors'
    && monitorId !== scene.effective_monitor;
}

function renderScenes() {
  byId('first-run').hidden = !onboarding || state.read_only;
  const byScene = new Map(state.scenes.map((scene) => [scene.id, []]));
  for (const binding of state.bindings) {
    for (const id of binding.scenes) byScene.get(id)?.push(binding);
  }
  byId('scene-list').replaceChildren(...state.scenes.map((scene) => {
    const isSelected = scene.id === sceneId;
    const count = byScene.get(scene.id).length;
    const desktops = scene.desktop_monitor_ids.length;
    const detail = scene.variants.length ? scene.variants.length + ' 構成'
      : count + ' ウィンドウ' + (desktops ? ' · ' + desktops + ' デスクトップ' : '');
    const item = button('', () => { sceneId = scene.id; redraw(); }, { focus: 'scene:' + scene.id });
    item.setAttribute('aria-pressed', String(isSelected));
    item.replaceChildren(...[
      el('span', 'icon-box ' + (isSelected ? 'active-scene' : 'neutral'), sceneArtwork(scene)),
      el('span', 'identity', el('strong', '', scene.name), el('small', '', detail)),
      isSelected ? el('span', 'check', icon('check')) : null,
    ].filter(Boolean));
    return item;
  }));
  const scene = selected();
  byId('scene-editor').hidden = !scene;
  if (scene) {
    const target = scene.target || state.target;
    byId('scene-name').textContent = scene.name;
    byId('editor-scene-icon')?.replaceChildren(sceneArtwork(scene));
    setOptions(byId('scene-target'), [['inherit', '共通設定を使う（' + scopeLabel() + '）'], ...targetOptions(scene.target)], targetOption(scene.target));
    const hint = byId('scene-target-hint');
    hint.textContent = missingMonitor;
    hint.hidden = target.monitor_policy === 'all_monitors' || state.monitors.some((m) => m.id === scene.effective_monitor);
    renderMonitors(byId('scene-monitor-map'), scene);
    renderVariants(scene, byScene.get(scene.id));
  }
  if (byId('binding-details').open) renderAllBindings();
}

function renderAllBindings() {
  byId('all-bindings').replaceChildren(...(state.bindings.length
    ? state.bindings.map((binding) => bindingRow(binding)) : [el('li', 'empty', '登録済みのウィンドウはありません。')]));
}

function variantTabId(variant) { return 'variant-tab-' + variant.id; }

function renderVariants(scene, bindings) {
  const variant = selectedVariant(scene);
  const desktops = new Set([...scene.desktop_monitor_ids, ...(variant?.desktop_monitor_ids || [])]);
  const tabs = byId('variant-tabs');
  const panel = byId('variant-panel');
  tabs.hidden = !variant;
  byId('common-windows').hidden = !variant;
  byId('edit-variant').hidden = !variant;
  if (variant) {
    tabs.replaceChildren(...scene.variants.map((item) => {
      const tab = button(item.name, () => selectVariant(scene, item), { focus: 'variant:' + item.id });
      tab.id = variantTabId(item);
      tab.setAttribute('role', 'tab');
      tab.setAttribute('aria-controls', panel.id);
      tab.setAttribute('aria-selected', String(item.id === variant.id));
      tab.tabIndex = item.id === variant.id ? 0 : -1;
      return tab;
    }));
    panel.setAttribute('role', 'tabpanel');
    panel.setAttribute('aria-labelledby', variantTabId(variant));
    renderBindingList(byId('common-bindings'), bindings.filter((binding) => binding.common_scenes.includes(scene.id)), scene, null, desktops);
  } else {
    tabs.replaceChildren();
    panel.removeAttribute('role');
    panel.removeAttribute('aria-labelledby');
  }
  byId('scene-windows').textContent = variant ? variant.name + 'で使うウィンドウ' : 'ウィンドウ';
  const rows = variant ? bindings.filter((binding) => binding.variants[scene.id]?.includes(variant.id)) : bindings;
  renderBindingList(byId('scene-bindings'), rows, scene, variant, desktops);
  renderSceneIcon(scene, variant, bindings);
}

function sceneIconChoices(scene, variant, bindings) {
  const current = (variant || scene).representative_binding_id || '';
  const members = bindings.filter((binding) => binding.common_scenes.includes(scene.id)
    || (variant && binding.variants[scene.id]?.includes(variant.id)));
  const available = members.filter((binding) => binding.enabled && binding.can_represent);
  const names = available.map((binding) => [binding.app,
    binding.title || binding.rule.value, binding.monitor_label].filter(Boolean).join(' · '));
  const counts = new Map();
  for (const name of names) counts.set(name, (counts.get(name) || 0) + 1);
  const ordinals = new Map();
  const labels = new Map(available.map((binding, index) => {
    const name = names[index];
    if (counts.get(name) === 1) return [binding.id, name];
    const number = (ordinals.get(name) || 0) + 1;
    ordinals.set(name, number);
    return [binding.id, name + '（登録 ' + number + '）'];
  }));
  const inherited = !!variant && labels.has(scene.representative_binding_id);
  const missing = current !== '' && !labels.has(current);
  const options = [['', inherited ? '共通の指定を使う' : '自動で選ぶ'], ...labels];
  if (missing) options.push([current, '以前の指定（利用できません）']);
  return { current, labels, options, missing, inherited };
}

function fillSceneIconPicker(picker, choices) {
  setOptions(picker, choices.options, choices.current);
  if (choices.missing) picker.selectedOptions[0].disabled = true;
  picker.disabled = state.read_only || choices.options.length === 1;
}

function renderSceneIcon(scene, variant, bindings) {
  const choices = sceneIconChoices(scene, variant, bindings);
  const common = byId('scene-common-icon');
  common.hidden = !variant;
  if (variant) {
    common.disabled = state.read_only || sceneIconChoices(scene, null, bindings).options.length === 1;
  }
  const context = byId('scene-icon-context');
  context.textContent = variant ? '構成「' + variant.name + '」' : '';
  context.hidden = !variant;
  fillSceneIconPicker(byId('scene-icon-window'), choices);
  const variantId = variant?.id ?? null;
  const artwork = sceneIconPreview(scene, variantId);
  const preview = byId('scene-icon-preview');
  const builtInFallback = state.icons.some(([id]) => id === scene.icon);
  const status = byId('scene-icon-status');
  let note = '';
  if (!choices.labels.size) note = 'アイコンに使える登録ウィンドウがありません。';
  else if ((!choices.current || choices.missing) && artwork) {
    const label = choices.labels.get(artwork.binding_id);
    if (label) note = (choices.inherited ? '共通の指定 · ' : '自動選択 · ') + label;
  }
  status.textContent = note;
  status.hidden = !note;
  preview.hidden = !artwork && !builtInFallback;
  preview.replaceChildren(sceneArtwork(scene, variantId, () => {
    preview.hidden = !builtInFallback;
    status.textContent = 'ランチャーには代替アイコンが表示されます。';
    status.hidden = false;
  }));
}

async function changeSceneIcon(event) {
  const scene = selected();
  const picker = event.currentTarget;
  if (!scene || pending || picker.disabled) return;
  const variant = selectedVariant(scene);
  const previous = (variant || scene).representative_binding_id || '';
  try {
    await request('set_scene_icon', { scene: scene.id, variant: variant?.id, binding_id: picker.value || null });
    showMessage();
    redraw();
  } catch (error) {
    picker.value = previous;
    showMessage(error.message);
  }
}

function openCommonSceneIcon() {
  const scene = selected();
  if (!scene || state.read_only || pending) return;
  const picker = el('select');
  const choices = sceneIconChoices(scene, null, state.bindings);
  fillSceneIconPicker(picker, choices);
  openDialog('共通のシーンアイコン', 'アイコンを個別に指定していない構成に適用します。',
    field('アイコンに使うウィンドウ', picker), '編集に反映', () => {
      if (picker.value === choices.current) return dismiss();
      return applyDialog('set_scene_icon', { scene: scene.id, binding_id: picker.value || null });
    }, { focus: picker });
}

function selectVariant(scene, variant) {
  editedVariants.set(scene.id, variant.id);
  redraw();
  byId(variantTabId(variant))?.focus({ preventScroll: true });
}

function renderBindingList(list, bindings, scene, variant, desktops) {
  const monitorIds = (variant || scene).desktop_monitor_ids || [];
  const rows = [
    ...bindings.map((binding) => bindingRow(binding, scene, variant, desktops)),
    ...monitorIds.map((id) => desktopRow(id, scene, variant)),
  ];
  list.replaceChildren(...(rows.length ? rows : [el('li', 'empty', 'ウィンドウやデスクトップはまだありません。')]));
}

function desktopRow(id, scene, variant) {
  const monitor = state.monitors.find((monitor) => monitor.id === id);
  const detail = monitor ? '画面 ' + monitor.number : '未接続の画面';
  const outside = monitor && outsideSceneTarget(scene, id);
  const remove = button('外す', () => act('remove_desktop', { scene: scene.id, variant: variant?.id, monitor: id }, () => {
    const add = byId(!variant && scene.variants.length ? 'add-common-windows' : 'add-windows');
    queueMicrotask(() => add.focus({ preventScroll: true }));
  }), { css: 'quiet sm danger-hover', edit: true, aria: detail + 'のデスクトップを' + (variant?.name || scene.name) + 'から外す' });
  return el('li', 'row labelled-row', rowIdentity('デスクトップ', detail, 'monitor'),
    el('div', 'actions', outside ? el('span', 'tag warn', '切り替える画面の外') : null, remove));
}

function bindingRow(binding, scene, variant, desktops) {
  const description = [binding.running ? binding.title : 'ウィンドウが見つかりません', binding.monitor_label].filter(Boolean).join(' · ');
  const outside = scene && binding.monitor_id && outsideSceneTarget(scene, binding.monitor_id);
  const tags = [];
  const seen = new Set();
  const pushTag = (text, tone = '') => {
    if (!seen.has(text)) {
      seen.add(text);
      tags.push([text, tone]);
    }
  };
  if (!binding.enabled) pushTag('無効', 'warn');
  if (binding.always) pushTag('常に表示', 'good');
  if (binding.scenes.length > 1) pushTag('他のシーンと共有');
  if (outside) pushTag('切り替える画面の外', 'warn');
  if (!outside && binding.running && binding.enabled && !binding.always && desktops?.has(binding.monitor_id)) {
    pushTag('デスクトップを表示する画面', 'warn');
  }
  for (const warning of binding.warnings) pushTag(warning, 'warn');

  const controls = el('div', 'actions',
    ...tags.map(([text, tone]) => el('span', 'tag' + (tone ? ' ' + tone : ''), text)),
    button(binding.ambiguous.length ? '候補を確認' : '詳細', () => openBinding(binding), {
      css: binding.ambiguous.length ? 'secondary sm' : 'quiet sm',
      aria: binding.app + ' の詳細',
      focus: 'binding:' + (scene?.id || '-') + ':' + binding.id,
    }),
    variant ? button('共通にする', () => act('share_in_scene', { scene: scene.id, id: binding.id }), {
      css: 'quiet sm', edit: true, aria: binding.app + ' をどの構成でも使う',
    }) : null,
    scene ? button('外す', () => act('remove_from_scene', { scene: scene.id, variant: variant?.id, id: binding.id }, () => {
      const add = byId(!variant && scene.variants.length ? 'add-common-windows' : 'add-windows');
      queueMicrotask(() => add.focus({ preventScroll: true }));
    }), { css: 'quiet sm danger-hover', edit: true, aria: binding.app + ' を' + (variant?.name || scene.name) + 'から外す' }) : null);
  return el('li', 'row labelled-row', rowIdentity(binding.app, description), controls);
}

const launcherFields = ['show_bar','ctrl_double_tap','orientation','cursor_popup_position','bar_transparency_percent',
  'button_size_dip','grip_size_dip','visible_slots','always_on_top','snap_to_edges','wheel_wrap','bar_display_mode'];

function syncVisualChoice(fieldId, value) {
  document.querySelectorAll('[data-choice-field="' + fieldId + '"]').forEach((btn) => {
    btn.setAttribute('aria-pressed', String(btn.dataset.choiceValue === value));
  });
}

function updateLauncherSlider(range) {
  const min = Number(range.min);
  const max = Number(range.max);
  const val = Number(range.value);
  const pct = max > min ? ((val - min) / (max - min)) * 100 : 0;
  range.style.setProperty('--pct', Math.max(0, Math.min(100, pct)) + '%');
  const preview = byId('bar-preview');
  if (range.dataset.rangeFor === 'button_size_dip') {
    preview.style.setProperty('--slot', Math.min(49, Math.max(24, val)) + 'px');
  } else if (range.dataset.rangeFor === 'bar_transparency_percent') {
    preview.style.setProperty('--bar-opacity', String((100 - val) / 100));
  }
}

function syncSliders() {
  document.querySelectorAll('[data-range-for]').forEach((range) => {
    const target = byId(range.dataset.rangeFor);
    if (!target) return;
    const val = Number(target.value);
    if (Number.isFinite(val)) {
      range.value = String(Math.max(Number(range.min), Math.min(Number(range.max), val)));
    }
    updateLauncherSlider(range);
  });
}

function renderLauncher() {
  const cfg = state.launcher;
  launcherFields.forEach((id) => {
    const node = byId(id);
    if (node.type === 'checkbox') node.checked = cfg[id];
    else if (!(invalidLauncher && node.type === 'number')) node.value = cfg[id];
  });
  syncVisualChoice('orientation', cfg.orientation);
  syncVisualChoice('cursor_popup_position', cfg.cursor_popup_position);
  syncSliders();

  byId('tray-hint').hidden = cfg.show_bar || cfg.ctrl_double_tap;
  byId('bar-monitors-band').hidden = !cfg.show_bar;
  if (cfg.show_bar) renderLauncherMonitors();
  const preview = byId('bar-preview');
  if (!cfg.show_bar) { preview.replaceChildren(el('small', '', '固定バーは非表示です。')); return; }
  const scenes = state.bar_scenes;
  const details = new Map(state.scenes.map((scene) => [scene.id, scene]));
  const bar = el('div', 'bar' + (cfg.orientation === 'vertical' ? ' vertical' : ''),
    el('span', 'grip', icon('grip')),
    ...scenes.map((scene) => {
      const detail = details.get(scene.id);
      const count = detail.variants.length;
      const visible = Math.min(count, 5);
      const preferred = detail.variants.findIndex(({ id }) => id === detail.preferred_variant);
      const current = count > 1 ? Math.round(preferred * (visible - 1) / (count - 1)) : 0;
      const marks = count > 1 ? el('span', 'variant-marks', ...Array.from({ length: visible }, (_, index) =>
        el('i', index === current ? 'preferred' : ''))) : null;
      const node = el('span', 'slot' + (scene.id === sceneId ? ' selected' : '') + (marks ? ' multi' : ''),
        sceneArtwork(detail), marks);
      node.title = scene.name;
      return node;
    }),
    state.overflow ? el('span', 'slot', icon('more')) : null);
  bar.setAttribute('role', 'img');
  bar.setAttribute('aria-label', ['固定バー ' + (cfg.orientation === 'vertical' ? '縦向き' : '横向き'), ...scenes.map((s) => s.name), ...(state.overflow ? ['その他のシーン'] : [])].join('、'));
  preview.replaceChildren(bar);
}

function defaultLauncherMonitorId() {
  const saved = state.launcher.position?.monitor_id;
  if (saved && state.monitors.some((m) => m.id === saved)) return saved;
  if (state.launcher_monitor && state.monitors.some((m) => m.id === state.launcher_monitor)) return state.launcher_monitor;
  return (state.monitors.find((m) => m.primary) || state.monitors[0])?.id || null;
}

function renderLauncherMonitors() {
  const cfg = state.launcher;
  const mode = cfg.bar_display_mode || 'single';
  const selectedIds = cfg.bar_monitor_ids || [];
  const hint = byId('bar-display-hint');
  const map = byId('launcher-monitor-map');
  const monitors = state.monitors;

  if (mode === 'selected_monitors' && !selectedIds.length) {
    hint.textContent = '表示する画面を1つ以上クリックして選んでください。';
    hint.className = 'notice';
  } else {
    hint.className = 'muted';
    hint.textContent = mode === 'all_monitors'
      ? '接続されているすべての画面に同じ固定バーを表示します。'
      : mode === 'selected_monitors'
        ? 'クリックした画面に固定バーを表示します（複数選択できます）。'
        : 'ドラッグでどの画面にも移動できます。';
  }

  if (!monitors.length) {
    map.replaceChildren(el('small', '', '接続されている画面はありません。'));
    map.style.width = '';
    map.style.height = '';
    return;
  }

  const singleMon = defaultLauncherMonitorId();
  const bounds = monitors.map(({rect}) => rect);
  const minX = Math.min(...bounds.map((r) => r.left)), minY = Math.min(...bounds.map((r) => r.top));
  const width = Math.max(1, Math.max(...bounds.map((r) => r.right)) - minX);
  const height = Math.max(1, Math.max(...bounds.map((r) => r.bottom)) - minY);
  const maxWidth = map.parentElement?.clientWidth ? Math.max(120, map.parentElement.clientWidth - 16) : (map.clientWidth || 210);
  const scale = Math.min(maxWidth / width, 80 / height);
  const mapW = Math.max(1, width * scale - 4);
  const rawH = Math.max(1, height * scale - 4);
  const mapH = Math.max(58, rawH);
  const offsetY = (mapH - rawH) / 2;

  map.replaceChildren(...monitors.map((m) => {
    const rect = m.rect;
    const label = '画面 ' + m.number;
    const primary = m.primary ? '（メイン）' : '';
    const active = mode === 'all_monitors' ? true
      : mode === 'selected_monitors' ? selectedIds.includes(m.id)
        : singleMon === m.id;
    const item = button(label, () => {
      if (mode !== 'selected_monitors') return;
      const next = selectedIds.includes(m.id)
        ? selectedIds.filter((id) => id !== m.id)
        : [...selectedIds, m.id];
      sendLauncher(next);
    }, {
      edit: mode === 'selected_monitors',
      disabled: mode !== 'selected_monitors',
      aria: label + primary + (m.name ? ' ' + m.name : ''),
      focus: 'launcher-map:' + m.id,
    });
    item.setAttribute('aria-pressed', String(active));
    item.title = label + primary + (m.name ? ' — ' + m.name : '');
    item.style.left = (rect.left - minX) * scale + 'px';
    item.style.top = offsetY + (rect.top - minY) * scale + 'px';
    item.style.width = Math.max(1, (rect.right - rect.left) * scale - 4) + 'px';
    item.style.height = Math.max(1, (rect.bottom - rect.top) * scale - 4) + 'px';
    return item;
  }));
  map.style.width = mapW + 'px';
  map.style.height = mapH + 'px';
}

function renderBehavior() {
  const all = state.target.monitor_policy === 'all_monitors';
  const missing = !all && !state.monitors.some((m) => m.id === state.effective_monitor);
  setOptions(byId('target'), targetOptions(state.target), targetOption(state.target));
  const hint = byId('monitor-hint');
  hint.textContent = missing ? missingMonitor : 'シーンで「共通設定を使う」を選ぶと、この設定が適用されます。';
  hint.className = missing ? 'notice' : '';
  byId('setup-next-row').hidden = !setup;
  byId('restore').checked = state.launcher.restore_all_on_switch;
  byId('focus').checked = state.launcher.focus_on_switch;
  byId('autostart').checked = state.autostart;

  renderMonitors(byId('monitor-map'));
}

function renderMonitors(map, scene) {
  const target = scene?.target || state.target;
  const effective = scene ? scene.effective_monitor : state.effective_monitor;
  const monitors = state.monitors;
  if (!monitors.length) {
    map.replaceChildren(el('small', '', '接続されている画面はありません。'));
    map.style.width = '';
    map.style.height = '';
    return;
  }
  const bounds = monitors.map(({rect}) => rect);
  const minX = Math.min(...bounds.map((r) => r.left)), minY = Math.min(...bounds.map((r) => r.top));
  const width = Math.max(1, Math.max(...bounds.map((r) => r.right)) - minX);
  const height = Math.max(1, Math.max(...bounds.map((r) => r.bottom)) - minY);
  const maxWidth = map.parentElement?.clientWidth ? Math.max(120, map.parentElement.clientWidth - 16) : (map.clientWidth || 210);
  const scale = Math.min(maxWidth / width, (scene ? 68 : 92) / height);
  const mapW = Math.max(1, width * scale - 4);
  const rawH = Math.max(1, height * scale - 4);
  const mapH = Math.max(58, rawH);
  const offsetY = (mapH - rawH) / 2;
  map.replaceChildren(...monitors.map((m) => {
    const rect = m.rect;
    const label = '画面 ' + m.number;
    const primary = m.primary ? '（メイン）' : '';
    const item = button(label, () => changeTarget('fixed:' + m.id, scene), {
      edit: true, aria: label + primary + (m.name ? ' ' + m.name : ''), focus: map.id + ':' + m.id,
    });
    item.setAttribute('aria-pressed', String(target.monitor_policy === 'all_monitors' || effective === m.id));
    item.title = label + primary + (m.name ? ' — ' + m.name : '');
    item.style.left = (rect.left - minX) * scale + 'px';
    item.style.top = offsetY + (rect.top - minY) * scale + 'px';
    item.style.width = Math.max(1, (rect.right - rect.left) * scale - 4) + 'px';
    item.style.height = Math.max(1, (rect.bottom - rect.top) * scale - 4) + 'px';
    return item;
  }));
  map.style.width = mapW + 'px';
  map.style.height = mapH + 'px';
}

const kinds = [['folder','フォルダー'],['file','ファイル'],['website','サイト']];
const keys = [
  ...Array.from({length: 26}, (_, i) => [65 + i, String.fromCharCode(65 + i)]),
  ...Array.from({length: 10}, (_, i) => [48 + i, String(i)]),
  ...Array.from({length: 24}, (_, i) => [112 + i, 'F' + (i + 1)]),
  [8,'Backspace'],[9,'Tab'],[13,'Enter'],[19,'Pause'],[20,'Caps Lock'],[27,'Esc'],[32,'Space'],[33,'Page Up'],[34,'Page Down'],
  [35,'End'],[36,'Home'],[37,'←'],[38,'↑'],[39,'→'],[40,'↓'],[44,'Print Screen'],[45,'Insert'],[46,'Delete'],
  ...Array.from({length: 10}, (_, i) => [96 + i, 'テンキー ' + i]),
  [106,'テンキー *'],[107,'テンキー +'],[109,'テンキー −'],[110,'テンキー .'],[111,'テンキー /'],
  [186,';'],[187,'='],[188,','],[189,'-'],[190,'.'],[191,'/'],[192,'`'],[219,'['],[220,'\\'],[221,']'],[222,"'"],
];
const mods = [[2,'Ctrl'],[1,'Alt'],[4,'Shift'],[8,'Win']];
function keyName(key) {
  return keys.find(([code]) => code === key)?.[1] || 'キー ' + key.toString(16).toUpperCase();
}
function hotkeyBadge(hotkey) {
  if (!hotkey) return el('span', 'keycap-empty', '未設定');
  const parts = [...mods.filter(([mask]) => mask & hotkey.mods).map(([, name]) => name), keyName(hotkey.key)];
  const nodes = [];
  parts.forEach((part, index) => {
    if (index > 0) nodes.push(el('span', 'keycap-plus', '+'));
    nodes.push(el('kbd', 'keycap', part));
  });
  return el('span', 'keycap-group', ...nodes);
}
function renderShortcuts() {
  byId('hotkeys').replaceChildren(...(state.scenes.length ? state.scenes.map((scene) =>
    el('li', 'row labelled-row', rowIdentity(scene.name, null, scene.icon), el('div', 'actions',
      hotkeyBadge(scene.hotkey),
      button('設定', () => openHotkey(scene), { css: 'quiet sm', edit: true, aria: scene.name + 'に切り替えるキーを設定', focus: 'hk:' + scene.id }))))
    : [el('li', 'empty', 'シーンを作ると、切替キーを設定できます。')]));
  byId('shortcut-list').replaceChildren(...(state.shortcuts.length ? state.shortcuts.map((item, index) =>
    el('li', 'row labelled-row', rowIdentity(item.name, item.target, item.kind === 'website' ? 'globe' : item.kind),
      el('div', 'actions', el('span', 'tag', kinds.find(([id]) => id === item.kind)?.[1]),
        button('編集', () => openShortcut(index), { css: 'quiet sm', edit: true, aria: item.name + ' を編集', focus: 'shortcut:' + index }))))
    : [el('li', 'empty', 'フォルダー、ファイル、サイトをここから追加できます。')]));
}

function openDialog(title, caption, content, submitLabel, onSubmit, { focus } = {}) {
  commitDialog = onSubmit;
  byId('dialog-title').textContent = title;
  byId('dialog-caption').textContent = caption || '';
  byId('dialog-caption').hidden = !caption;
  dialogBody.replaceChildren(...(Array.isArray(content) ? content : [content]));
  byId('dialog-cancel').textContent = onSubmit ? 'キャンセル' : '閉じる';
  dialogSubmit.hidden = !onSubmit;
  dialogSubmit.disabled = false;
  dialogSubmit.textContent = submitLabel || '';
  showDialogError();
  if (!dialog.open) dialog.showModal();
  dialogBody.scrollTop = 0;
  (focus || byId('dialog-cancel')).focus({ preventScroll: true });
}

function dismiss() {
  dialog.close();
  commitDialog = undefined;
}

function confirm(title, caption, label, callback) {
  openDialog(title, caption, [], label, callback);
}

function runDialogAction(handler) {
  return async () => {
    try {
      if (pending) return;
      showDialogError();
      await handler();
    } catch (error) { showDialogError(error.message); }
  };
}

async function applyDialog(action, args, next) {
  const extra = await request(action, args);
  dismiss();
  next?.(extra);
  redraw();
}

function openCreate() {
  if (pending || state.read_only) return;
  const name = input('', 'name');
  name.required = true;
  name.placeholder = '例：開発、調べもの、会議';
  openDialog('シーンを作る', '作業ごとに表示するウィンドウをまとめます。', field('シーン名', name), '作成', () =>
    applyDialog('create_scene', { name: name.value }, ({ scene }) => {
      sceneId = scene;
      queueMicrotask(() => byId('add-windows').focus());
    }), { focus: name });
}

function openSceneDetails() {
  const scene = selected();
  if (!scene || pending) return;
  const name = input(scene.name);
  name.required = true;
  const options = state.icons.map(([id, name]) => [id, name]);
  options.push(['custom', 'ファイルから選ぶ']);
  const builtIn = state.icons.some(([id]) => id === scene.icon);
  const presets = select(options, builtIn ? scene.icon : 'custom');
  const path = input(builtIn ? '' : scene.icon);
  path.readOnly = true;
  const choose = button('ファイルを選ぶ…', runDialogAction(async () => {
    const result = await request('browse', { kind: 'image' });
    if (result?.path) { path.value = result.path; presets.value = 'custom'; imageField.hidden = false; }
  }), { css: 'secondary sm', edit: true });
  const imageField = el('div', 'stack', field('代替アイコンのファイル', path), el('div', 'actions', choose));
  imageField.hidden = builtIn;
  presets.addEventListener('change', () => { imageField.hidden = presets.value !== 'custom'; });
  const [pin, pinned] = check('固定バーに表示する', scene.pinned);
  const order = select(state.scenes.map((_, index) => [String(index), (index + 1) + ' 番目']), String(state.scenes.indexOf(scene)));
  const layouts = el('div', 'stack', el('h3', '', '保存したウィンドウ配置'),
    el('p', '', scene.layouts ? scene.layouts + ' 画面分の配置があります。' : '保存された配置はありません。'),
    scene.layouts ? el('div', 'actions', button('保存した配置を削除', () => confirm('保存した配置を削除しますか？',
      'シーンのウィンドウ登録はそのままです。', '配置を削除', () =>
        applyDialog('delete_layout', { id: scene.id })), { css: 'secondary sm', edit: true })) : null);
  const remove = el('div', 'actions dialog-danger-row', button('シーンを削除', () => confirm('「' + scene.name + '」を削除しますか？',
    'このシーンの切替キーと保存した配置も削除されます。ほかのシーンに共有したウィンドウは残ります。', 'シーンを削除',
    () => applyDialog('delete_scene', { id: scene.id })), { css: 'danger sm', edit: true }));
  for (const ctrl of [name, presets, pinned, order]) ctrl.disabled = state.read_only;
  openDialog('シーンの詳細設定', '', [field('シーン名', name),
    field('代替アイコン', presets, '登録ウィンドウのアイコンを取得できない場合に表示します。'),
    imageField, pin, field('表示の順番', order), layouts, remove],
    '編集に反映', state.read_only ? undefined : () => applyDialog('edit_scene', {
      id: scene.id, name: name.value, icon: presets.value === 'custom' ? path.value : presets.value,
      pinned: pinned.checked, order: Number(order.value),
    }), { focus: state.read_only ? undefined : name });
}

function openVariantEditor(edit) {
  const scene = selected();
  if (!scene || state.read_only || pending) return;
  const variant = edit ? selectedVariant(scene) : null;
  const original = !scene.variants.length ? input('標準') : null;
  const name = input(variant?.name || '');
  name.required = true;
  if (original) original.required = true;
  const remove = variant ? el('div', 'actions dialog-danger-row', button('構成を削除', () => {
    const caption = 'この構成だけで使うウィンドウがシーンから外れます。'
      + (scene.variants.length === 2 ? '残る構成のウィンドウはシーンに引き継ぎます。' : '');
    confirm('「' + variant.name + '」を削除しますか？', caption, '構成を削除', () =>
      applyDialog('delete_variant', { scene: scene.id, variant: variant.id }, () => {
        editedVariants.delete(scene.id);
        queueMicrotask(() => byId('create-variant').focus({ preventScroll: true }));
      }));
  }, { css: 'danger sm', edit: true })) : null;
  openDialog(variant ? '構成の設定' : '構成を追加',
    original ? '登録済みのウィンドウは元の構成に引き継ぎます。' : '', [
      ...(original ? [field('元の構成名', original)] : []),
      field(original ? '新しい構成名' : '構成名', name),
      ...(remove ? [remove] : []),
    ], variant ? '編集に反映' : '追加', () => variant
      ? applyDialog('edit_variant', { scene: scene.id, variant: variant.id, name: name.value })
      : applyDialog('create_variant', { scene: scene.id, original_name: original?.value, name: name.value }, ({ variant }) => {
        editedVariants.set(scene.id, variant);
        queueMicrotask(() => byId('add-windows').focus({ preventScroll: true }));
      }), { focus: name });
}

async function openWindowPicker(common = false) {
  if (!selected() || state.read_only || pending) return;
  try {
    await request('refresh');
    redraw();
    const scene = selected();
    if (!scene) return;
    const variant = common ? null : selectedVariant(scene);
    const target = scene.target || state.target;
    const bindings = new Map(state.bindings.map((binding) => [binding.id, binding]));
    const list = el('div');
    const search = el('input');
    search.type = 'search';
    search.placeholder = '名前・タイトル・画面番号で絞り込み…';
    const normalized = (text) => text.normalize('NFKC').toLowerCase().replace(/画面\s*(\d+)/g, '画面$1');
    const rows = [];
    const chosen = [];
    const desktops = [];
    for (const monitor of state.monitors) {
      const screen = '画面 ' + monitor.number;
      const shared = scene.desktop_monitor_ids.includes(monitor.id);
      const already = shared || variant?.desktop_monitor_ids?.includes(monitor.id);
      const outside = outsideSceneTarget(scene, monitor.id);
      const status = already ? (shared && variant ? 'どの構成でも使用' : '追加済み')
        : outside ? '切り替える画面の外' : 'この画面の登録済みウィンドウを最小化';
      const [label, box] = check('デスクトップ', false, [screen, monitor.name, status].filter(Boolean).join(' · '));
      box.disabled = Boolean(already || outside);
      box.value = monitor.id;
      if (!box.disabled) desktops.push(box);
      list.append(label);
      rows.push({ label, monitor: normalized(screen), text: normalized(['デスクトップ', screen, monitor.name].join(' ')) });
    }
    for (const candidate of state.candidates) {
      const binding = bindings.get(candidate.binding_id);
      const shared = binding?.common_scenes.includes(scene.id);
      const already = shared || (variant && binding?.variants[scene.id]?.includes(variant.id));
      const blocked = candidate.blocked || (outsideSceneTarget(scene, candidate.monitor_id) ? '切り替える画面の外' : null);
      const status = [candidate.title, candidate.monitor, already ? (shared && variant ? 'どの構成でも使用' : '追加済み') : blocked,
        candidate.ambiguous ? '登録済みウィンドウの候補です。先に登録の候補を確認してください' : null,
        !already && candidate.scenes.some((id) => id !== scene.id) ? '他のシーンと共有' : null, ...candidate.warnings];
      const [label, box] = check(candidate.app, false, [...new Set(status.filter(Boolean))].join(' · '));
      box.disabled = Boolean(already || blocked || candidate.ambiguous);
      box.value = candidate.key;
      if (!box.disabled) chosen.push(box);
      list.append(label);
      rows.push({
        label, monitor: normalized(candidate.monitor),
        text: normalized([candidate.app, candidate.title, candidate.monitor].join(' ')),
      });
    }
    const summary = el('p', 'meta');
    summary.setAttribute('role', 'status');
    const filter = () => {
      const words = normalized(search.value).trim().split(/\s+/).filter(Boolean);
      let visible = 0;
      for (const row of rows) {
        row.label.hidden = !words.every((word) =>
          /^画面\d+$/.test(word) ? row.monitor === word : row.text.includes(word));
        if (!row.label.hidden) visible++;
      }
      summary.textContent = !rows.length ? '候補が見つかりません。画面の接続や開いているアプリを確認してください。'
        : visible ? '候補 ' + visible + ' 件' : '一致する候補がありません。検索語を変えてください。';
    };
    search.addEventListener('input', filter);
    search.addEventListener('keydown', (event) => {
      if (event.key === 'Enter' && !event.isComposing) event.preventDefault();
    });
    const updateSelection = () => {
      const count = [...chosen, ...desktops].filter((box) => box.checked).length;
      dialogSubmit.disabled = !count;
      dialogSubmit.textContent = count ? '選択した ' + count + ' 件を追加' : '追加';
    };
    list.addEventListener('change', updateSelection);
    const destination = variant?.name || (common ? 'どの構成でも使うウィンドウ' : '');
    openDialog('ウィンドウ・デスクトップを追加', [scene.name, destination, scopeLabel(target)].filter(Boolean).join(' ／ '),
      [...(rows.length ? [field('名前・タイトル・画面で検索', search)] : []), summary, list],
      '追加', () => applyDialog('add_windows', {
        scene: scene.id, variant: variant?.id, candidates: chosen.filter((box) => box.checked).map((box) => box.value),
        desktop_monitor_ids: desktops.filter((box) => box.checked).map((box) => box.value),
      }, () => { onboarding = false; }), { focus: rows.length ? search : undefined });
    filter();
    updateSelection();
  } catch (error) { showMessage(error.message); }
}

function openBinding(binding) {
  if (pending) return;
  const readOnly = state.read_only;
  const checks = state.scenes.map((scene) => {
    const [label, box] = check(scene.name, binding.common_scenes.includes(scene.id), scene.variants.length ? 'どの構成でも使う' : null);
    box.disabled = readOnly;
    const options = scene.variants.map((variant) => {
      const [row, option] = check(variant.name, Boolean(binding.variants[scene.id]?.includes(variant.id)));
      option.disabled = readOnly || box.checked;
      box.addEventListener('change', () => { option.disabled = readOnly || box.checked; });
      return { row, option, id: variant.id };
    });
    const group = el('div', '', label, options.length ? el('div', 'binding-variant-options', ...options.map(({ row }) => row)) : null);
    return { group, box, options, id: scene.id };
  });
  const scenes = el('fieldset', 'rule-box', el('legend', '', '登録先のシーンと構成'), ...checks.map(({ group }) => group));
  const [always, isAlways] = check('シーンを切り替えても常に表示する', binding.always);
  const [enabled, isEnabled] = check('このウィンドウの登録を有効にする', binding.enabled);
  const type = select([['any','ウィンドウ名を問わない'],['contains','指定した文字を含む'],
    ['prefix','指定した文字から始まる'],['exact','指定した名前と一致'],['regex','正規表現']], binding.rule.type);
  const value = input(binding.rule.value || '');
  const condition = field('一致させる文字', value);
  const monitorChoices = [['', '画面を問わない'], ...state.monitors.map((m) => [m.id, '画面 ' + m.number + (m.name ? ' — ' + m.name : '')])];
  if (binding.monitor && !state.monitors.some((m) => m.id === binding.monitor)) monitorChoices.push([binding.monitor, '未接続の画面（現在の設定）']);
  const monitor = select(monitorChoices, binding.monitor || '');
  const rules = el('details', '', el('summary', '', el('span', '', '再起動後に見分ける条件'), icon('down')), el('div', 'stack',
    field('ウィンドウ名の条件', type), condition, field('登録したウィンドウを探す画面', monitor),
    el('p', '', '名前には口座番号などが含まれる場合があります。必要な文字だけを設定してください。')));
  const updateRule = () => { condition.hidden = type.value === 'any'; value.required = !condition.hidden; };
  updateRule();
  type.addEventListener('change', updateRule);
  for (const ctrl of [type, value, monitor, isAlways, isEnabled]) ctrl.disabled = readOnly;
  const ambiguity = el('div', 'stack');
  if (binding.ambiguous.length) {
    ambiguity.append(el('p', 'callout warn', '一致するウィンドウが複数あります。確認できるまで、この登録は切替で操作しません。'));
    if (!readOnly) {
      ambiguity.append(el('div', 'actions', button('対象のウィンドウを選ぶ', () => chooseCandidate(binding), { css: 'secondary sm' })));
    }
  }
  const remove = el('div', 'actions dialog-danger-row', button('すべてのシーンから登録を解除', () =>
    confirm('「' + binding.app + '」の登録を解除しますか？', '関連するすべてのシーンから外れます。', '登録を解除',
      () => applyDialog('delete_binding', { id: binding.id })), { edit: true, css: 'danger sm' }));
  openDialog(binding.app + ' の登録', binding.title || 'ウィンドウが見つかりません',
    [ambiguity, scenes, always, enabled, rules, remove], '編集に反映', readOnly ? undefined : () =>
      applyDialog('edit_binding', { id: binding.id, scenes: checks.filter(({box}) => box.checked).map(({id}) => id),
        variants: Object.fromEntries(checks.filter(({ box }) => !box.checked).map(({ id, options }) =>
          [id, options.filter(({ option }) => option.checked).map(({ id }) => id)])),
        always: isAlways.checked, enabled: isEnabled.checked, rule: { type: type.value, value: type.value === 'any' ? null : value.value },
        monitor: monitor.value || null }));
}

function chooseCandidate(binding) {
  const choices = state.candidates.filter((candidate) => binding.ambiguous.includes(candidate.key));
  const list = el('div');
  for (const candidate of choices) {
    const [label, option] = check(candidate.app, false, [candidate.title, candidate.monitor, candidate.blocked].filter(Boolean).join(' · '), 'radio');
    option.name = 'candidate';
    option.value = candidate.key;
    option.disabled = Boolean(candidate.blocked);
    list.append(label);
  }
  list.addEventListener('change', () => { dialogSubmit.disabled = !list.querySelector('input:checked'); });
  if (!choices.length) list.append(el('p', '', '状態を更新して対象ウィンドウを確認してください。'));
  openDialog('対象のウィンドウを確認', '実際に操作したいウィンドウを一つ選びます。',
    list, 'このウィンドウに決める', () => applyDialog('choose_window', {
      id: binding.id, candidate: list.querySelector('input:checked').value,
    }));
  dialogSubmit.disabled = true;
}

async function inspect() {
  const scene = selected();
  if (!scene || pending) return;
  try {
    const variant = selectedVariant(scene);
    const result = await request('inspect', { scene: scene.id, variant: variant?.id });
    const group = (label, items) => el('div', 'stack', el('h3', '', label),
      items.length ? el('ul', 'rows', ...items.map(({ window, reason }) => el('li', '',
        rowIdentity(window.app, [window.title, window.monitor, reason].filter(Boolean).join(' · ')))))
        : el('p', '', '該当なし'));
    const warnings = result.warnings.map((warning) => el('p', 'callout warn', warning));
    const title = variant ? scene.name + ' / ' + variant.name : scene.name;
    openDialog('「' + title + '」に切り替えると', '', [
      ...warnings,
      group('表示する', result.restore.map((window) => ({ window }))),
      group('最小化する', result.minimize.map((window) => ({ window }))),
      group('表示状態を保つ', result.keep),
    ]);
  } catch (error) { showMessage(error.message); }
}

function openHotkey(scene) {
  const chosen = scene.hotkey;
  const options = [['0','設定しない'], ...keys.map(([key, label]) => [String(key), label])];
  if (chosen && !keys.some(([key]) => key === chosen.key)) options.push([String(chosen.key), keyName(chosen.key)]);
  const key = select(options, String(chosen?.key || 0));
  const modifiers = mods.map(([mask, name]) => {
    const [label, box] = check(name, !!(mask & (chosen?.mods ?? 0)));
    return { label, box, mask };
  });
  const values = () => ({
    scene: scene.id, modifiers: modifiers.reduce((sum, {box,mask}) => sum | (box.checked ? mask : 0), 0),
    key: Number(key.value) || null,
  });
  const warn = el('p', 'callout warn', '修飾キーなしでは、ほかのアプリのキー操作と重なる場合があります。');
  const controls = el('div', 'actions', ...modifiers.map(({label}) => label));
  function sync() { const data = values(); warn.hidden = !data.key || Boolean(data.modifiers); }
  controls.addEventListener('change', sync);
  key.addEventListener('change', sync);
  sync();
  openDialog('「' + scene.name + '」に切り替えるキー', 'Kiri を開いていないときも Windows 全体で有効です。',
    [field('キー', key), controls, warn], '編集に反映', () => {
      const data = values();
      if (data.key && !data.modifiers && (data.key !== chosen?.key || chosen?.mods)) {
        confirm('修飾キーを付けずに設定しますか？', '普段の入力や他のアプリのショートカットに影響することがあります。',
          'このキーに設定', () => applyDialog('set_hotkey', data));
        return;
      }
      return applyDialog('set_hotkey', data);
    }, { focus: key });
}

function openShortcut(index) {
  if (state.read_only || pending) return;
  const current = state.shortcuts[index];
  const name = input(current?.name || '');
  name.required = true;
  const kind = select(kinds, current?.kind || 'folder');
  const target = input(current?.target || '');
  target.required = true;
  const browse = button('参照…', runDialogAction(async () => {
    const result = await request('browse', { kind: kind.value });
    if (result?.path) target.value = result.path;
  }), { css: 'secondary sm' });
  kind.addEventListener('change', () => { browse.hidden = kind.value === 'website'; });
  browse.hidden = kind.value === 'website';
  const order = current ? select(state.shortcuts.map((_, i) => [String(i), (i + 1) + ' 番目']), String(index)) : null;
  const edit = current ? el('div', 'actions dialog-danger-row',
    button('削除', () => confirm('ショートカットを削除しますか？', current.name, '削除',
      () => applyDialog('delete_shortcut', { index })), { css: 'danger sm' })) : null;
  openDialog(current ? 'ショートカットを編集' : 'ショートカットを追加', 'カーソル付近に開くランチャーから呼び出せます。',
    [field('表示名', name), field('種類', kind), field('場所', target, 'フォルダーやファイルのパス、または http://・https:// の URL。'),
      el('div', 'actions', browse), order ? field('表示の順番', order) : null, edit].filter(Boolean),
    '編集に反映', () => applyDialog('edit_shortcut', { index: current ? index : null, order: order ? Number(order.value) : state.shortcuts.length, shortcut: {
      name: name.value, kind: kind.value, target: target.value,
    } }), { focus: name });
}

function saveEdits() {
  if (!state?.dirty || pending || invalidLauncher) return;
  const {show_bar, ctrl_double_tap} = state.launcher;
  showMessage();
  if (!show_bar && !ctrl_double_tap) {
    confirm('タスクトレイからだけ開きますか？', '固定バーと Ctrl の二度押しがオフになります。タスクトレイから設定を開き直せます。',
      '変更を保存', async () => {
        const result = await request('save', { tray_only_confirmed: true });
        dismiss();
        redraw();
        if (result.warning) showMessage(result.warning);
      });
  } else void act('save', { tray_only_confirmed: false }, (result) => {
    if (result.warning) showMessage(result.warning);
  });
}

async function closeSettings() {
  if (pending) return;
  if (state?.dirty || invalidLauncher || dialog.open) {
    confirm('保存していない変更を破棄しますか？', '閉じると、この画面での編集は失われます。',
      '破棄して閉じる', () => request('close', { discard: true }));
  } else await act('close', { discard: false });
}

function sendLauncher(overrideMonitors) {
  const controls = launcherFields.map(byId);
  invalidLauncher = controls.some((node) => node.type === 'number' && !node.checkValidity());
  syncSliders();
  renderFooter();
  if (invalidLauncher) { showMessage('固定バーの各項目に、指定された範囲の値を入力してください。'); return; }
  showMessage();
  const values = Object.fromEntries(controls.map((node) => [node.id, node.type === 'checkbox' ? node.checked
    : node.type === 'number' ? node.valueAsNumber : node.value]));
  let barMonitorIds = Array.isArray(overrideMonitors)
    ? overrideMonitors
    : [...(state.launcher.bar_monitor_ids || [])];
  if (values.bar_display_mode === 'selected_monitors' && !Array.isArray(overrideMonitors) && !barMonitorIds.length) {
    const fallback = defaultLauncherMonitorId();
    if (fallback) barMonitorIds = [fallback];
  }
  values.bar_monitor_ids = barMonitorIds;
  void act('launcher', { values });
}

function sendBehavior(event) {
  void act('behavior', {
    restore: state.launcher.restore_all_on_switch,
    focus: state.launcher.focus_on_switch,
    autostart: state.autostart,
    verbose: state.verbose,
    [event.target.id]: event.target.checked,
  });
}

async function restorePreview() {
  if (pending) return;
  try {
    const windows = await request('recovery_preview');
    const rows = windows.length ? el('ul','rows', ...windows.map((win) => el('li','', rowIdentity(win.app, win.title))))
      : el('p', '', 'いま復元できるウィンドウはありません。');
    openDialog('復元できるウィンドウ', 'Kiri が最小化したウィンドウだけを元に戻します。', rows,
      'ウィンドウを復元', windows.length ? () => applyDialog('restore', { candidates: windows.map((win) => win.key) },
        ({ restored }) => showMessage(restored + ' 件のウィンドウを復元しました。', true)) : undefined);
  } catch (error) { showMessage(error.message); }
}

function importSettings() {
  const load = async () => {
    const result = await request('import');
    if (!result?.imported) return;
    if (dialog.open) dismiss();
    invalidLauncher = false;
    onboarding = false;
    showMessage('設定を読み込みました。「変更を保存」で反映します。' +
      (result.warnings.length ? ' 未対応の設定項目が ' + result.warnings.length + ' 件あります。' : ''), true);
    redraw();
  };
  if (state.dirty || invalidLauncher) {
    confirm('編集中の内容を置き換えますか？', '読み込んだ設定は「変更を保存」で反映されます。',
      'ファイルを選ぶ', load);
  } else void load().catch((error) => showMessage(error.message));
}

function setupSidebarSearch() {
  const inputNode = byId('settings-search');
  const clearBtn = byId('settings-search-clear');
  const navNode = byId('sidebar-nav');
  const resultsNode = byId('search-results');
  if (!inputNode || !resultsNode) return;

  const normalize = (text) => text.normalize('NFKC').toLowerCase();
  const clear = () => {
    inputNode.value = '';
    clearBtn.hidden = true;
    navNode.hidden = false;
    resultsNode.hidden = true;
    resultsNode.replaceChildren();
  };

  const jumpTo = (item) => {
    clear();
    go(item.page);
    if (item.details) {
      const detailsNode = byId(item.details);
      if (detailsNode) {
        detailsNode.open = true;
        if (item.details === 'binding-details' && state) renderAllBindings();
      }
    }
    const block = byId(item.page)?.querySelector('[data-search-block="' + item.block + '"]');
    if (block) {
      block.scrollIntoView({ behavior: 'smooth', block: 'center' });
      block.classList.remove('search-hit');
      void block.offsetWidth;
      block.classList.add('search-hit');
    }
  };

  const renderResults = () => {
    const query = normalize(inputNode.value).trim();
    clearBtn.hidden = !query;
    if (!query) {
      navNode.hidden = false;
      resultsNode.hidden = true;
      resultsNode.replaceChildren();
      return;
    }
    navNode.hidden = true;
    resultsNode.hidden = false;
    const words = query.split(/\s+/).filter(Boolean);
    const hits = searchIndex.filter((item) => {
      const haystack = normalize(item.title + ' ' + item.pageLabel + ' ' + item.keywords);
      return words.every((w) => haystack.includes(w));
    });
    if (!hits.length) {
      resultsNode.replaceChildren(el('div', 'search-empty', '一致する設定が見つかりません'));
      return;
    }
    resultsNode.replaceChildren(...hits.map((item) => {
      const btn = el('button', 'search-result-item',
        el('span', 'search-result-title', item.title),
        el('span', 'search-result-meta', item.pageLabel));
      btn.type = 'button';
      btn.addEventListener('click', () => jumpTo(item));
      return btn;
    }));
  };

  inputNode.addEventListener('input', renderResults);
  inputNode.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      clear();
      inputNode.blur();
    } else if (event.key === 'Enter' && !event.isComposing) {
      resultsNode.querySelector('.search-result-item')?.click();
    }
  });
  clearBtn.addEventListener('click', () => { clear(); inputNode.focus(); });
}

document.querySelectorAll('[data-icon]').forEach((node) => node.prepend(icon(node.dataset.icon)));
document.querySelectorAll('[data-icon-end]').forEach((node) => node.append(icon(node.dataset.iconEnd)));
setupSidebarSearch();

document.querySelectorAll('[data-choice-field]').forEach((btn) => {
  btn.addEventListener('click', () => {
    const fieldId = btn.dataset.choiceField;
    const value = btn.dataset.choiceValue;
    const control = byId(fieldId);
    if (!control || control.disabled || control.value === value) return;
    control.value = value;
    syncVisualChoice(fieldId, value);
    sendLauncher();
  });
});

document.querySelectorAll('[data-range-for]').forEach((range) => {
  const target = byId(range.dataset.rangeFor);
  if (!target) return;
  range.addEventListener('input', () => {
    target.value = range.value;
    updateLauncherSlider(range);
  });
  range.addEventListener('change', () => {
    target.value = range.value;
    sendLauncher();
  });
  target.addEventListener('input', () => {
    const val = Number(target.value);
    if (Number.isFinite(val)) {
      range.value = String(Math.max(Number(range.min), Math.min(Number(range.max), val)));
      updateLauncherSlider(range);
    }
  });
});

nav.forEach((node) => node.addEventListener('click', () => go(node.dataset.page)));
byId('start-setup').addEventListener('click', () => { setup = true; go('behavior'); });
byId('setup-next').addEventListener('click', () => { setup = false; go('scenes'); byId('create-scene').focus(); });
byId('create-scene').addEventListener('click', openCreate);
byId('add-windows').addEventListener('click', () => openWindowPicker());
byId('add-common-windows').addEventListener('click', () => openWindowPicker(true));
byId('create-variant').addEventListener('click', () => openVariantEditor(false));
byId('edit-variant').addEventListener('click', () => openVariantEditor(true));
byId('scene-icon-window').addEventListener('change', changeSceneIcon);
byId('scene-common-icon').addEventListener('click', openCommonSceneIcon);
byId('variant-tabs').addEventListener('keydown', (event) => {
  const scene = selected();
  if (!scene || !['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
  event.preventDefault();
  const variants = scene.variants;
  const index = variants.indexOf(selectedVariant(scene));
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? variants.length - 1
    : (index + variants.length + (event.key === 'ArrowLeft' ? -1 : 1)) % variants.length;
  selectVariant(scene, variants[next]);
});
byId('scene-details').addEventListener('click', openSceneDetails);
byId('inspect').addEventListener('click', inspect);
byId('binding-details').addEventListener('toggle', (event) => {
  if (state && event.target.open) renderAllBindings();
  else byId('all-bindings').replaceChildren();
});
byId('refresh-bindings').addEventListener('click', () => act('refresh'));
byId('refresh-monitors').addEventListener('click', () => act('refresh'));
byId('target').addEventListener('change', (event) => changeTarget(event.target.value));
byId('scene-target').addEventListener('change', (event) => changeTarget(event.target.value, selected()));
launcherFields.forEach((id) => byId(id).addEventListener('change', () => sendLauncher()));
['restore','focus','autostart','verbose'].forEach((id) => byId(id).addEventListener('change', sendBehavior));
byId('reset-position').addEventListener('click', () => act('reset_position', {}, () => showMessage('保存すると固定バーの位置が初期化されます。', true)));
byId('new-shortcut').addEventListener('click', () => openShortcut());
byId('recovery-preview').addEventListener('click', restorePreview);
byId('export').addEventListener('click', () => act('export', {}, (result) => { if (result?.exported) showMessage('保存済みの設定を書き出しました。', true); }));
byId('import').addEventListener('click', importSettings);
byId('open-folder').addEventListener('click', () => act('open_folder'));
byId('save').addEventListener('click', saveEdits);
byId('discard').addEventListener('click', () => {
  if (pending) return;
  confirm('保存していない変更を破棄しますか？', '最後に保存した設定に戻ります。', '変更を破棄', () =>
    applyDialog('discard', {}, () => { invalidLauncher = false; showMessage(); }));
});
byId('dialog-cancel').addEventListener('click', () => { if (!pending) dismiss(); });
byId('dialog-close')?.addEventListener('click', () => { if (!pending) dismiss(); });
dialog.addEventListener('cancel', (event) => {
  event.preventDefault();
  if (!pending) dismiss();
});
byId('dialog-form').addEventListener('submit', (event) => {
  event.preventDefault();
  if (commitDialog && !pending && !dialogSubmit.disabled) void runDialogAction(commitDialog)();
});
document.addEventListener('keydown', (event) => {
  if (event.ctrlKey && !event.altKey && event.key.toLowerCase() === 's' && !dialog.open) {
    event.preventDefault();
    saveEdits();
  }
});
new ResizeObserver(() => {
  if (!state) return;
  if (visited === 'launcher' && state.launcher.show_bar) renderLauncherMonitors();
  if (visited === 'behavior') renderMonitors(byId('monitor-map'));
  if (visited === 'scenes' && selected()) renderMonitors(byId('scene-monitor-map'), selected());
}).observe(content);

const darkScheme = matchMedia('(prefers-color-scheme: dark)');
function syncAppearance() {
  bridge.postMessage({ request_id: 0, action: 'appearance', dark: darkScheme.matches });
}
darkScheme.addEventListener('change', syncAppearance);

request('initialize').then((extra) => {
  onboarding = Boolean(extra.first_run);
  go(requestedPage || extra.page);
  requestAnimationFrame(() => root.classList.remove('no-anim'));
  // A hidden WebView can throttle animation callbacks. Signal after updating the DOM.
  bridge.postMessage({ request_id: 0, action: 'rendered', dark: darkScheme.matches });
}).catch(() => bridge.postMessage({ request_id: 0, action: 'startup_failed' }));
