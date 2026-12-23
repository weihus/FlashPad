import '@fontsource/inter/latin-400.css';
import './styles.css';
import {
  copyText,
  hideWindow,
  onDesktopNotice,
  onEditorOpened,
  onResidentChanged,
  setResident,
  shortcutUnavailable,
} from './desktop';
import { closeUpdatePanel, setupUpdateUi } from './update-ui';
import { closeWindowPresets, setupWindowLayout } from './window-layout';

const editor = document.querySelector<HTMLTextAreaElement>('#editor')!;
const count = document.querySelector<HTMLSpanElement>('#word-count')!;
const feedback = document.querySelector<HTMLDivElement>('#feedback')!;
const cleanup = document.querySelector<HTMLButtonElement>('#cleanup')!;
const restore = document.querySelector<HTMLButtonElement>('#history')!;
const theme = document.querySelector<HTMLButtonElement>('#theme')!;
const actions = document.querySelector<HTMLDivElement>('.window-actions')!;
const copy = document.querySelector<HTMLButtonElement>('#copy')!;
const pin = document.querySelector<HTMLButtonElement>('#pin')!;
const hide = document.querySelector<HTMLButtonElement>('#hide')!;

const defaultSize = 18;
const maxHistory = 5;
const themeKey = 'flashpad.theme';
const history: string[] = [];
const words = new Intl.Segmenter('zh', { granularity: 'word' });
const han = /\p{Script=Han}/gu;
let fontSize = defaultSize;
let copying = false;
let composing = false;
let installingUpdate = false;
let resident = false;
let residentHintShown = false;
let feedbackTimer: number | undefined;
let checkedShortcut = false;

function showFeedback(message: string, duration = 950) {
  window.clearTimeout(feedbackTimer);
  feedback.textContent = message;
  feedback.dataset.visible = 'true';
  feedbackTimer = window.setTimeout(() => {
    feedback.dataset.visible = 'false';
  }, duration);
}

function focusAtEnd() {
  editor.focus({ preventScroll: true });
  const end = editor.value.length;
  editor.setSelectionRange(end, end);
  editor.scrollTop = editor.scrollHeight;
}

function updateToolbar() {
  let total = 0;
  for (const { segment, isWordLike } of words.segment(editor.value)) {
    if (isWordLike) total += segment.match(han)?.length ?? 1;
  }
  count.textContent = `${total} 字`;
  const empty = editor.value === '';
  const locked = copying || installingUpdate;
  editor.readOnly = locked;
  copy.disabled = locked || empty;
  cleanup.disabled = locked || empty;
  restore.disabled = locked || !empty || history.length === 0;
}

function applyTheme(dark: boolean) {
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  theme.setAttribute('aria-pressed', String(dark));
}

function adjustSize(size: number) {
  fontSize = Math.min(48, Math.max(14, size));
  document.documentElement.style.setProperty('--editor-size', `${fontSize}px`);
  showFeedback(`${Math.round(fontSize * 10) / 10}px`);
}

function reflectResident(value: boolean) {
  resident = value;
  pin.setAttribute('aria-pressed', String(value));
  pin.title = value ? '退出常驻' : '常驻：钉在最上层，复制后不隐藏';
  actions.dataset.resident = String(value);
}

async function hideEditor() {
  closeUpdatePanel();
  closeWindowPresets();
  // Hiding the editor always ends resident mode.
  reflectResident(false);
  try {
    await hideWindow();
  } catch (error) {
    console.error(error);
    showFeedback('无法隐藏窗口', 3000);
  }
}

async function copyAndClear() {
  if (copying || installingUpdate || editor.value === '') return;
  const draft = editor.value;
  copying = true;
  updateToolbar();

  try {
    await copyText(draft);
    history.push(draft);
    if (history.length > maxHistory) history.shift();
    editor.value = '';
    if (resident) {
      showFeedback('已复制');
      focusAtEnd();
    } else {
      await hideEditor();
    }
  } catch (error) {
    console.error(error);
    showFeedback('剪贴板写入失败，草稿已保留', 3500);
  } finally {
    copying = false;
    updateToolbar();
  }
}

function restoreDraft() {
  if (copying || installingUpdate || editor.value !== '') return;
  const draft = history.pop();
  if (draft === undefined) return;
  editor.value = draft;
  updateToolbar();
  focusAtEnd();
}

function cleanBlankLines() {
  if (copying || installingUpdate) return;
  const text = editor.value;
  editor.value = text.trim() === '' ? '' : text
    .replace(/^(?:[^\S\n]*\n)+|(?:\n[^\S\n]*)+$/g, '')
    .replace(/\n(?:[^\S\n]*\n){2,}/g, '\n\n');
  updateToolbar();
  focusAtEnd();
}

async function toggleResident() {
  pin.disabled = true;
  try {
    const value = await setResident(!resident);
    reflectResident(value);
    if (value && !residentHintShown) {
      residentHintShown = true;
      showFeedback('常驻：复制后不再隐藏，Esc 收起', 4200);
    }
  } catch (error) {
    console.error(error);
    showFeedback('无法更改常驻状态', 3000);
  } finally {
    pin.disabled = false;
    // Clicking the pin can leave focus on the button; typing should keep working.
    if (document.activeElement !== editor) editor.focus({ preventScroll: true });
  }
}

function onOpen() {
  closeWindowPresets();
  focusAtEnd();
  if (checkedShortcut) return;
  checkedShortcut = true;
  void shortcutUnavailable().then((unavailable) => {
    if (unavailable) showFeedback('Alt / Option + Space 不可用，请从托盘打开', 5200);
  }).catch(console.error);
}

try {
  applyTheme(localStorage.getItem(themeKey) === 'dark');
} catch (error) {
  console.error(error);
}
updateToolbar();
focusAtEnd();
setupWindowLayout(() => editor.focus({ preventScroll: true }), showFeedback);
setupUpdateUi({
  beforeOpen: closeWindowPresets,
  focusEditor: () => editor.focus({ preventScroll: true }),
  installBlocked: () => {
    if (copying || composing) return '请等复制或输入完成后再安装。';
    if (editor.value !== '') return '请先复制或清空当前草稿，再安装更新。';
  },
  lockEditor: (locked) => {
    installingUpdate = locked;
    updateToolbar();
  },
});
void onEditorOpened(onOpen).catch(console.error);
void onDesktopNotice((message) => showFeedback(message, 3500)).catch(console.error);
void onResidentChanged(reflectResident).catch(console.error);
window.addEventListener('focus', () => {
  if (!checkedShortcut) onOpen();
});

editor.addEventListener('input', updateToolbar);
editor.addEventListener('compositionstart', () => { composing = true; });
editor.addEventListener('compositionend', () => { composing = false; });
copy.addEventListener('click', () => void copyAndClear());
restore.addEventListener('click', restoreDraft);
cleanup.addEventListener('click', cleanBlankLines);
hide.addEventListener('click', () => void hideEditor());

theme.addEventListener('click', () => {
  const dark = document.documentElement.dataset.theme !== 'dark';
  applyTheme(dark);
  try {
    localStorage.setItem(themeKey, dark ? 'dark' : 'light');
  } catch (error) {
    console.error(error);
    showFeedback('无法记住主题偏好', 3000);
  }
});

pin.addEventListener('click', () => void toggleResident());

window.addEventListener('keydown', (event) => {
  if (event.isComposing || event.keyCode === 229) return;
  if (event.key === 'Escape') {
    event.preventDefault();
    if (event.repeat) return;
    if (closeUpdatePanel() || closeWindowPresets()) editor.focus({ preventScroll: true });
    else if (!copying) void hideEditor();
    return;
  }
  if (!(event.ctrlKey || event.metaKey) || event.altKey) return;

  switch (event.key.toLowerCase()) {
    case '=':
    case '+':
      event.preventDefault();
      adjustSize(fontSize + 1);
      break;
    case '-':
      event.preventDefault();
      adjustSize(fontSize - 1);
      break;
    case '0':
      event.preventDefault();
      adjustSize(defaultSize);
      break;
    case 'enter':
      event.preventDefault();
      if (!event.repeat) void copyAndClear();
      break;
    case 'z':
      if (!event.shiftKey && editor.value === '' && history.length > 0) {
        event.preventDefault();
        if (!event.repeat) restoreDraft();
      }
      break;
    case 'p':
      if (event.shiftKey) {
        event.preventDefault();
        if (!event.repeat) void toggleResident();
      }
      break;
  }
});

window.addEventListener('wheel', (event) => {
  if (!(event.ctrlKey || event.metaKey) || event.deltaY === 0) return;
  event.preventDefault();
  const unit = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 16 :
    event.deltaMode === WheelEvent.DOM_DELTA_PAGE ? window.innerHeight : 1;
  const change = Math.max(-3, Math.min(3, -event.deltaY * unit * 0.02));
  adjustSize(fontSize + change);
}, { passive: false });
