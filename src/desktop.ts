import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { writeText } from '@tauri-apps/plugin-clipboard-manager';

export const inDesktop = isTauri();

export async function hideWindow() {
  if (inDesktop) {
    await invoke('hide_editor');
  } else if (document.activeElement instanceof HTMLElement) {
    document.activeElement.blur();
  }
}

export function setResident(resident: boolean) {
  return inDesktop
    ? invoke<boolean>('set_resident', { resident })
    : Promise.resolve(resident);
}

export function copyText(text: string) {
  return inDesktop ? writeText(text) : navigator.clipboard.writeText(text);
}

export function onEditorOpened(callback: () => void) {
  return inDesktop ? listen('editor-opened', callback) : Promise.resolve();
}

export function onDesktopNotice(callback: (message: string) => void) {
  return inDesktop ? listen<string>('desktop-notice', ({ payload }) => callback(payload)) : Promise.resolve();
}

export function onResidentChanged(callback: (resident: boolean) => void) {
  return inDesktop ? listen<boolean>('resident-changed', ({ payload }) => callback(payload)) : Promise.resolve();
}

export function shortcutUnavailable() {
  return inDesktop ? invoke<boolean>('shortcut_unavailable') : Promise.resolve(false);
}
