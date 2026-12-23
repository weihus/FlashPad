import {
  checkForUpdate,
  downloadUpdate,
  inDesktop,
  installUpdate,
  onUpdatePanelRequested,
  onUpdateStatus,
  openUpdateRelease,
  takeUpdatePanelRequest,
  updateStatus,
  type UpdateStatus,
  type UpdateView,
} from './desktop';

const host = document.querySelector<HTMLDivElement>('#window-update')!;
const toggle = document.querySelector<HTMLButtonElement>('#update-toggle')!;
const panel = document.querySelector<HTMLElement>('#update-panel')!;
const title = document.querySelector<HTMLHeadingElement>('#update-title')!;
const message = document.querySelector<HTMLParagraphElement>('#update-message')!;
const problem = document.querySelector<HTMLParagraphElement>('#update-problem')!;
const primary = document.querySelector<HTMLButtonElement>('#update-primary')!;
const release = document.querySelector<HTMLButtonElement>('#update-release')!;
const later = document.querySelector<HTMLButtonElement>('#update-later')!;

const notable: UpdateStatus[] = ['available', 'downloading', 'downloadFailed', 'ready', 'installing', 'installFailed'];
const copy: Record<UpdateStatus, string> = {
  disabled: '此构建未启用应用内更新。可从发布页下载正式版。',
  manual: '请通过包管理器或发布页安装新版。',
  idle: '检查是否有新的稳定版。',
  checking: '正在检查稳定版…',
  current: '已是最新稳定版。',
  checkFailed: '暂时无法检查更新，请检查网络后重试。',
  available: '可下载新版。下载时可以继续写。',
  downloading: '正在下载更新…',
  downloadFailed: '下载或校验更新失败。可以重试，或从发布页下载。',
  ready: '更新已校验。重启会清空内存中的草稿历史。',
  installing: '正在安装更新…',
  installFailed: '无法安装更新。可以重试，或从发布页下载。',
};

interface EditorHooks {
  beforeOpen: () => void;
  focusEditor: () => void;
  installBlocked: () => string | undefined;
  lockEditor: (locked: boolean) => void;
}

let view: UpdateView = { revision: -1, status: 'idle', version: null, percent: null };

function render() {
  const { status, version, percent } = view;
  host.hidden = panel.hidden && !notable.includes(status);
  host.dataset.open = String(!panel.hidden);
  host.dataset.available = String(['available', 'ready', 'installFailed'].includes(status));
  const showVersion = notable.includes(status) && version;
  title.textContent = showVersion ? `更新到 v${version}` : '软件更新';
  message.textContent = status === 'downloading' && percent !== null ? `正在下载更新 · ${percent}%` : copy[status];
  const action = status === 'idle' || status === 'checkFailed' ? '检查更新' :
    status === 'available' ? '下载更新' : status === 'downloadFailed' ? '重新下载' :
    status === 'ready' || status === 'installFailed' ? '安装并重启' : '';
  primary.hidden = !action;
  primary.textContent = action;
  release.hidden = !['disabled', 'manual', 'checkFailed', 'downloadFailed', 'installFailed'].includes(status);
  later.textContent = notable.includes(status) ? '稍后' : '关闭';
  if (!panel.hidden && (document.activeElement === primary && primary.hidden ||
      document.activeElement === release && release.hidden)) title.focus({ preventScroll: true });
}

export function closeUpdatePanel() {
  if (panel.hidden) return false;
  panel.hidden = true;
  toggle.setAttribute('aria-expanded', 'false');
  render();
  return true;
}

export function setupUpdateUi(hooks: EditorHooks) {
  if (!inDesktop) return;

  let busy = false;
  function showProblem(text: string) {
    problem.textContent = text;
    problem.hidden = !text;
  }

  function openPanel() {
    hooks.beforeOpen();
    showProblem('');
    panel.hidden = false;
    toggle.setAttribute('aria-expanded', 'true');
    render();
    title.focus({ preventScroll: true });
  }

  function reflect(next: UpdateView) {
    if (next.revision < view.revision) return;
    if (next.status !== view.status) showProblem('');
    view = next;
    render();
  }

  async function handleTray() {
    if (await takeUpdatePanelRequest()) openPanel();
  }

  async function act() {
    if (busy) return;
    const status = view.status;
    const installing = status === 'ready' || status === 'installFailed';
    if (installing) {
      const blocker = hooks.installBlocked();
      if (blocker) {
        showProblem(blocker);
        return;
      }
      hooks.lockEditor(true);
    }
    busy = true;
    showProblem('');
    try {
      if (status === 'idle' || status === 'checkFailed') await checkForUpdate();
      else if (status === 'available' || status === 'downloadFailed') await downloadUpdate();
      else if (installing) await installUpdate();
      reflect(await updateStatus());
    } catch (error) {
      console.error(error);
      showProblem('暂时无法完成更新操作，请重试。');
    } finally {
      busy = false;
      if (installing) hooks.lockEditor(false);
    }
  }

  toggle.addEventListener('click', () => {
    if (closeUpdatePanel()) hooks.focusEditor();
    else openPanel();
  });
  later.addEventListener('click', () => {
    closeUpdatePanel();
    hooks.focusEditor();
  });
  primary.addEventListener('click', () => void act());
  release.addEventListener('click', () => void openUpdateRelease().catch((error) => {
    console.error(error);
    showProblem('无法打开浏览器。请在 GitHub Releases 上查找 FlashPad。');
  }));
  document.addEventListener('pointerdown', (event) => {
    if (!host.contains(event.target as Node) && closeUpdatePanel()) hooks.focusEditor();
  }, { capture: true });
  host.addEventListener('focusout', (event) => {
    if (event.relatedTarget instanceof Node && !host.contains(event.relatedTarget)) closeUpdatePanel();
  });

  void onUpdateStatus(reflect).then(() => updateStatus()).then(reflect).catch(console.error);
  void onUpdatePanelRequested(() => void handleTray().catch(console.error))
    .then(handleTray).catch(console.error);
}
