import { EVENTS, onEvent, type LibraryChanged, type WorkId } from "../ipc";

function isTauri() {
  return "isTauri" in window && window.isTauri === true;
}

export interface Thumb {
  workId?: WorkId;
  src: string;
  size: number;
}

interface Pending {
  controller: AbortController;
  result: Promise<string>;
  users: number;
  workId?: WorkId;
}

const ready = new Map<string, { url: string; workId?: WorkId }>();
const pending = new Map<string, Pending>();
const preloaders = new Map<() => void, WorkId | undefined>();

export function watchPreload(workId: WorkId | undefined, stop: () => void) {
  preloaders.set(stop, workId);
  return () => {
    preloaders.delete(stop);
    stop();
  };
}

function discard(key: string) {
  const entry = ready.get(key);
  if (entry?.url.startsWith("blob:")) URL.revokeObjectURL(entry.url);
  ready.delete(key);
}

export function invalidateThumbs(change: LibraryChanged) {
  const ids = new Set([...change.updated, ...change.removed]);
  const affected = (id?: WorkId) =>
    change.reset || (id === undefined ? ids.size > 0 : ids.has(id));
  // 先停止旧版本队列，否则取消在途请求后会继续读取下一页。
  for (const [stop, id] of preloaders) {
    if (affected(id)) {
      preloaders.delete(stop);
      stop();
    }
  }
  for (const [key, entry] of ready) if (affected(entry.workId)) discard(key);
  for (const [key, entry] of pending) {
    if (affected(entry.workId)) {
      pending.delete(key);
      entry.controller.abort();
    }
  }
}

let cacheEnabled = true;
// 缓存跨页面保留，监听也跟随窗口生命周期。
if (isTauri()) {
  void onEvent(EVENTS.libraryChanged, invalidateThumbs).catch(() => {
    cacheEnabled = false;
    invalidateThumbs({ reset: true, updated: [], added: [], removed: [] });
  });
}

async function read({ src, size }: Thumb, signal: AbortSignal) {
  if (isTauri()) {
    // WebView 的 CSP 仅允许 img 读取页面协议，且 img-src 允许 data:、不允许 blob:。
    const image = new Image();
    image.crossOrigin = "anonymous";
    const cancel = () => image.removeAttribute("src");
    signal.addEventListener("abort", cancel);
    try {
      image.src = src;
      await image.decode();
      signal.throwIfAborted();
      const canvas = document.createElement("canvas");
      const scale = Math.min(
        1,
        (size * 2) / image.naturalWidth,
        (size * 3) / image.naturalHeight,
      );
      canvas.width = Math.max(1, Math.round(image.naturalWidth * scale));
      canvas.height = Math.max(1, Math.round(image.naturalHeight * scale));
      const context = canvas.getContext("2d");
      if (!context) throw new Error("无法生成缩略图");
      context.drawImage(image, 0, 0, canvas.width, canvas.height);
      return canvas.toDataURL("image/webp", 0.88);
    } finally {
      signal.removeEventListener("abort", cancel);
      cancel();
    }
  }
  const response = await fetch(src, { signal });
  if (!response.ok) throw new Error("无法加载缩略图");
  const blob = await response.blob();
  signal.throwIfAborted();
  return URL.createObjectURL(blob);
}

export function acquireThumb(thumb: Thumb) {
  // pageUrl 已包含版本 id、页码与 rev。
  const { src, size, workId } = thumb;
  const key = JSON.stringify([workId, src, size]);
  const hit = ready.get(key);
  if (hit) {
    ready.delete(key);
    ready.set(key, hit);
    return { result: Promise.resolve(hit.url), release() {} };
  }
  let request = pending.get(key);
  if (!request) {
    const controller = new AbortController();
    const result = read(thumb, controller.signal)
      .then((url) => {
        if (controller.signal.aborted) {
          if (url.startsWith("blob:")) URL.revokeObjectURL(url);
          controller.signal.throwIfAborted();
        }
        ready.set(key, { url, workId });
        if (ready.size > 800) discard(ready.keys().next().value!);
        return url;
      })
      .finally(() => {
        if (pending.get(key)?.controller === controller) pending.delete(key);
      });
    request = { controller, result, users: 0, workId };
    pending.set(key, request);
  }
  const entry = request;
  entry.users++;
  return {
    result: entry.result,
    release() {
      if (--entry.users === 0 && pending.get(key) === entry) {
        pending.delete(key);
        entry.controller.abort();
      }
      if (!cacheEnabled) discard(key);
    },
  };
}
