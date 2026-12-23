import {
  applyWindowPreset,
  inDesktop,
  saveWindowPreset,
  windowPresets,
} from './desktop';
import { setupWindowResize } from './window-resize';

const layout = document.querySelector<HTMLDivElement>('#window-layout')!;
const toggle = document.querySelector<HTMLButtonElement>('#window-presets-toggle')!;
const panel = document.querySelector<HTMLDivElement>('#window-presets')!;
const presetButtons = Array.from(panel.querySelectorAll<HTMLButtonElement>('[data-apply-preset]'));
const presetKeys = ['Digit1', 'Digit2', 'Digit3'];

export function closeWindowPresets() {
  if (panel.hidden) return false;
  panel.hidden = true;
  toggle.setAttribute('aria-expanded', 'false');
  return true;
}

export function setupWindowLayout(focusEditor: () => void, showFeedback: (message: string, duration?: number) => void) {
  if (!inDesktop) return;

  const isMac = navigator.platform.startsWith('Mac');
  const modifier = isMac ? '⌘' : 'Ctrl+';
  layout.hidden = false;
  setupWindowResize((error) => {
    console.error(error);
    showFeedback('无法调整窗口尺寸', 3000);
  });

  let presetChange = Promise.resolve();
  function changePreset(slot: number, save: boolean) {
    closeWindowPresets();
    focusEditor();
    presetChange = presetChange.then(async () => {
      if (save) {
        await saveWindowPreset(slot);
        showFeedback(`已保存到预设 ${slot + 1}`);
      } else {
        await applyWindowPreset(slot);
        showFeedback(`预设 ${slot + 1}`);
      }
    }).catch((error) => {
      console.error(error);
      showFeedback(save ? '无法保存窗口预设' : '无法切换窗口预设', 3000);
    });
  }

  presetButtons.forEach((button, slot) => {
    button.title = `切换到预设 ${slot + 1}（${modifier}Shift+${slot + 1}）`;
  });

  toggle.addEventListener('click', () => {
    if (closeWindowPresets()) {
      focusEditor();
      return;
    }
    panel.hidden = false;
    toggle.setAttribute('aria-expanded', 'true');
    presetButtons[0].focus({ preventScroll: true });
    void windowPresets().then((presets) => {
      presetButtons.forEach((button, slot) => {
        const { width, height } = presets[slot];
        button.querySelector('.preset-size')!.textContent = `${width} × ${height}`;
      });
    }).catch((error) => {
      console.error(error);
      showFeedback('无法读取窗口预设', 3000);
    });
  });

  panel.addEventListener('click', (event) => {
    const button = (event.target as Element).closest<HTMLButtonElement>('button');
    if (!button) return;
    const save = button.dataset.savePreset;
    changePreset(Number(save ?? button.dataset.applyPreset), save !== undefined);
  });

  layout.addEventListener('focusout', (event) => {
    if (event.relatedTarget instanceof Node && !layout.contains(event.relatedTarget)) {
      closeWindowPresets();
    }
  });
  document.addEventListener('pointerdown', (event) => {
    if (!layout.contains(event.target as Node) && closeWindowPresets()) focusEditor();
  }, { capture: true });
  window.addEventListener('blur', () => closeWindowPresets());

  window.addEventListener('keydown', (event) => {
    if (event.isComposing || event.keyCode === 229 || event.altKey || !event.shiftKey) return;
    if (isMac ? !event.metaKey || event.ctrlKey : !event.ctrlKey || event.metaKey) return;
    const slot = presetKeys.indexOf(event.code);
    if (slot === -1) return;
    event.preventDefault();
    if (!event.repeat) changePreset(slot, false);
  });
}
