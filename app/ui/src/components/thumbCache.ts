import {
  countPerf,
  perfStart,
  elapsedPerf,
  isCurrentPerfTimer,
  type PerfTimer,
} from "../state/perfDiag";
import { EVENTS, onEvent, type LibraryChanged, type WorkId } from "../ipc";
import {
  boundLibrary,
  documentClosed,
  isFrozen,
  whenActive,
} from "../ipc/desktop";

function isTauri() {
  return "isTauri" in window && window.isTauri === true;
}

export interface Thumb {
  workId?: WorkId;
  src: string;
  size: number;
}

interface Pending {
  controller?: AbortController;
  thumb: Thumb;
  visible: number;
  inReader: number;
  queued: PerfTimer | undefined;
  resolve: (url: string) => void;
  reject: (error: unknown) => void;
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
      cancel(key, entry);
    }
  }
}

let cacheEnabled = true;
function resetThumbs() {
  invalidateThumbs({ reset: true, updated: [], added: [], removed: [] });
}
documentClosed.addEventListener("abort", resetThumbs);

// 只有宿主核实选库、恢复完偏好之后才能监听业务事件。
export async function startThumbCache() {
  if (!isTauri()) return;
  try {
    await onEvent(EVENTS.libraryChanged, invalidateThumbs);
  } catch {
    cacheEnabled = false;
    resetThumbs();
  }
}

async function read({ src }: Thumb, signal: AbortSignal) {
  const started = perfStart();
  if (isTauri()) {
    // WebView 的 CSP 仅允许 img 读取页面协议，且 img-src 允许 data:、不允许 blob:。
    const image = new Image();
    image.crossOrigin = "anonymous";
    const cancel = () => image.removeAttribute("src");
    signal.addEventListener("abort", cancel);
    try {
      // 协议图片的 load 是可观察的拉取边界，其后统计解码时间。
      let loaded: PerfTimer | undefined;
      if (started !== undefined)
        image.onload = () => {
          image.onload = null;
          if (signal.aborted || !isCurrentPerfTimer(started)) return;
          elapsedPerf("fetchMs", started);
          loaded = perfStart();
        };
      image.src = src;
      await image.decode();
      signal.throwIfAborted();
      elapsedPerf("decodeMs", loaded ?? started);
      return src;
    } finally {
      if (started !== undefined) image.onload = null;
      signal.removeEventListener("abort", cancel);
      cancel();
    }
  }
  const response = await fetch(src, { signal });
  if (!response.ok) throw new Error("无法加载缩略图");
  const blob = await response.blob();
  signal.throwIfAborted();
  elapsedPerf("fetchMs", started);
  return URL.createObjectURL(blob);
}

const concurrency = 4;
let paused = false;
let waitingForThaw = false;

function interrupt(entry: Pending) {
  countPerf("cancels");
  entry.controller?.abort();
  entry.controller = undefined;
}

function cancel(key: string, entry: Pending) {
  pending.delete(key);
  interrupt(entry);
  entry.reject(new DOMException("已取消", "AbortError"));
  // 批量卸载或失效时，等本轮全部释放后再调度。
  void Promise.resolve().then(pump);
}

// 暂停时只保留使用者订阅，恢复时按最新可见性重新调度。
export function setThumbLoadingPaused(value: boolean) {
  if (paused === value) return;
  paused = value;
  if (!paused) {
    pump();
    return;
  }
  for (const entry of pending.values()) {
    if (entry.inReader) continue;
    interrupt(entry);
    entry.queued = perfStart();
  }
}

function pump() {
  if (isFrozen()) {
    if (!waitingForThaw && !documentClosed.aborted) {
      waitingForThaw = true;
      whenActive(() => {
        waitingForThaw = false;
        pump();
      });
    }
    return;
  }
  const jobs = [...pending.entries()];
  let slots = concurrency - jobs.filter(([, job]) => job.controller).length;
  for (const [key, job] of jobs.sort(
    ([, a], [, b]) => Number(b.visible > 0) - Number(a.visible > 0),
  )) {
    if (!slots) break;
    if (job.controller || (paused && !job.inReader)) continue;
    slots--;
    const controller = new AbortController();
    job.controller = controller;
    elapsedPerf("queueMs", job.queued);
    void read(job.thumb, controller.signal).then(
      (url) => {
        if (controller.signal.aborted) {
          if (url.startsWith("blob:")) URL.revokeObjectURL(url);
          return;
        }
        pending.delete(key);
        ready.set(key, { url, workId: job.workId });
        if (ready.size > 800) discard(ready.keys().next().value!);
        job.resolve(url);
        pump();
      },
      (error) => {
        if (controller.signal.aborted) return;
        pending.delete(key);
        job.reject(error);
        pump();
      },
    );
  }
}

export function acquireThumb(
  thumb: Thumb,
  priority: "visible" | "preload" | "reader" = "visible",
) {
  const { src, size, workId } = thumb;
  if (documentClosed.aborted)
    return {
      result: Promise.reject<string>(new DOMException("已取消", "AbortError")),
      release() {},
    };
  const { libraryUid, dataGeneration, selectionEpoch } = boundLibrary();
  const key = JSON.stringify([
    libraryUid,
    dataGeneration,
    selectionEpoch,
    workId,
    src,
    size,
  ]);
  const hit = ready.get(key);
  if (hit) {
    countPerf("cacheHits");
    ready.delete(key);
    ready.set(key, hit);
    return { result: Promise.resolve(hit.url), release() {} };
  }
  let request = pending.get(key);
  countPerf(request ? "cacheHits" : "cacheMisses");
  if (!request) {
    let resolve!: Pending["resolve"];
    let reject!: Pending["reject"];
    const result = new Promise<string>((ok, fail) => {
      resolve = ok;
      reject = fail;
    });
    request = {
      thumb,
      workId,
      result,
      resolve,
      reject,
      users: 0,
      visible: 0,
      inReader: 0,
      queued: perfStart(),
    };
    pending.set(key, request);
  }
  const entry = request;
  entry.users++;
  if (priority !== "preload") entry.visible++;
  if (priority === "reader") entry.inReader++;
  pump();
  return {
    result: entry.result,
    release() {
      if (priority !== "preload") entry.visible--;
      if (priority === "reader") entry.inReader--;
      if (--entry.users === 0 && pending.get(key) === entry) cancel(key, entry);
      else if (
        paused &&
        priority === "reader" &&
        !entry.inReader &&
        entry.controller &&
        pending.get(key) === entry
      ) {
        interrupt(entry);
        entry.queued = perfStart();
        void Promise.resolve().then(pump);
      }
      if (!cacheEnabled) discard(key);
    },
  };
}
