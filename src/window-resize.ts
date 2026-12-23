import {
  setWindowResizeBounds,
  startWindowResize,
  windowResizeBounds,
  type ResizeDirection,
  type WindowBounds,
} from './desktop';

export function setupWindowResize(onError: (error: unknown) => void) {
  const frame = document.querySelector<HTMLDivElement>('#resize-frame')!;
  const isMac = navigator.platform.startsWith('Mac');
  let resizing = false;
  frame.hidden = false;

  frame.addEventListener('pointerdown', (start) => {
    if (start.button !== 0 || !start.isPrimary || resizing) return;
    const handle = start.target as HTMLElement;
    const direction = handle.dataset.resize as ResizeDirection | undefined;
    if (!direction) return;
    start.preventDefault();
    if (!isMac) {
      void startWindowResize(direction).catch(onError);
      return;
    }

    handle.setPointerCapture(start.pointerId);
    resizing = true;
    const listeners = new AbortController();
    const options = { signal: listeners.signal };
    const left = direction.includes('West');
    const top = direction.includes('North');
    const horizontal = left ? -1 : Number(direction.includes('East'));
    const vertical = top ? -1 : Number(direction.includes('South'));
    let bounds: WindowBounds | undefined;
    let motion: PointerEvent | undefined;
    let updating = false;
    let moved = false;
    let ended = false;

    async function update() {
      if (updating || !bounds || !motion) return;
      const dx = motion.screenX - start.screenX;
      const dy = motion.screenY - start.screenY;
      const width = Math.max(bounds.minWidth, bounds.width + horizontal * dx);
      const height = Math.max(bounds.minHeight, bounds.height + vertical * dy);
      const x = left ? bounds.x + bounds.width - width : bounds.x;
      const y = top ? bounds.y + bounds.height - height : bounds.y;
      motion = undefined;
      updating = true;
      try {
        await setWindowResizeBounds({ ...bounds, x, y, width, height });
      } catch (error) {
        motion = undefined;
        finish();
        onError(error);
      } finally {
        updating = false;
        if (motion) void update();
        else if (ended) resizing = false;
      }
    }

    function finish() {
      ended = true;
      listeners.abort();
      if (!updating && !motion) resizing = false;
    }

    handle.addEventListener('pointermove', (event) => {
      if (event.pointerId !== start.pointerId) return;
      moved = true;
      motion = event;
      void update();
    }, options);
    handle.addEventListener('pointerup', (event) => {
      if (event.pointerId !== start.pointerId) return;
      if (event.screenX !== start.screenX || event.screenY !== start.screenY || moved) {
        motion = event;
        void update();
      }
      finish();
    }, options);
    handle.addEventListener('lostpointercapture', (event) => {
      if (event.pointerId === start.pointerId) finish();
    }, options);
    window.addEventListener('blur', finish, options);
    void windowResizeBounds().then((initial) => {
      bounds = initial;
      void update();
    }).catch((error) => {
      motion = undefined;
      finish();
      onError(error);
    });
  });
}
