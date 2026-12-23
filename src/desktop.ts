import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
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

export interface WindowSize {
  width: number;
  height: number;
}

export interface WindowBounds extends WindowSize {
  x: number;
  y: number;
  minWidth: number;
  minHeight: number;
}

export function windowPresets() {
  return invoke<WindowSize[]>('window_presets');
}

export function applyWindowPreset(slot: number) {
  return invoke('apply_window_preset', { slot });
}

export function saveWindowPreset(slot: number) {
  return invoke('save_window_preset', { slot });
}

export type ResizeDirection = Parameters<ReturnType<typeof getCurrentWindow>['startResizeDragging']>[0];

export function startWindowResize(direction: ResizeDirection) {
  return getCurrentWindow().startResizeDragging(direction);
}

export function windowResizeBounds() {
  return invoke<WindowBounds>('window_resize_bounds');
}

export function setWindowResizeBounds(bounds: WindowBounds) {
  return invoke('set_window_resize_bounds', { bounds });
}

export type UpdateStatus = 'disabled' | 'manual' | 'idle' | 'checking' | 'current' |
  'checkFailed' | 'available' | 'downloading' | 'downloadFailed' | 'ready' | 'installing' | 'installFailed';

export interface UpdateView {
  revision: number;
  status: UpdateStatus;
  version: string | null;
  percent: number | null;
}

export function updateStatus() {
  return invoke<UpdateView>('update_status');
}

export function onUpdateStatus(callback: (view: UpdateView) => void) {
  return listen<UpdateView>('update-status', ({ payload }) => callback(payload));
}

export function onUpdatePanelRequested(callback: () => void) {
  return listen('update-panel-requested', callback);
}

export function takeUpdatePanelRequest() {
  return invoke<boolean>('take_update_panel_request');
}

export const checkForUpdate = () => invoke('check_for_update');
export const downloadUpdate = () => invoke('download_update');
export const installUpdate = () => invoke('install_update');
export const openUpdateRelease = () => invoke('open_update_release');
