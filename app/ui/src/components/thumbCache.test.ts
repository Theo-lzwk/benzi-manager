import { writeUiPref } from "../state/uiPrefs";
import { buildPerfSummary, resetPerfStats } from "../state/perfDiag";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { LibraryChanged } from "../ipc";

const events = vi.hoisted(() => {
  vi.stubGlobal("isTauri", true);
  return {
    notify: undefined as ((change: LibraryChanged) => void) | undefined,
  };
});
vi.mock("../ipc", () => ({
  EVENTS: { libraryChanged: "library:changed" },
  onEvent: async (name: string, handler: (change: LibraryChanged) => void) => {
    if (name === "library:changed") events.notify = handler;
    return () => {};
  },
}));
import {
  startThumbCache,
  setThumbLoadingPaused,
  acquireThumb,
  invalidateThumbs,
} from "./thumbCache";

const page = (index: number, workId = 1) => ({
  workId,
  src: "/page/1/" + index + "?v=1",
  size: 112,
});
beforeEach(() => {
  vi.stubGlobal("isTauri", false);
  let id = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => ({ ok: true, blob: async () => new Blob() })),
  );
  vi.spyOn(URL, "createObjectURL").mockImplementation(() => "blob:" + ++id);
  vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
});
afterEach(() => {
  writeUiPref("diag.perfEnabled", "false");
  setThumbLoadingPaused(false);
  resetPerfStats();
  invalidateThumbs({ added: [], updated: [], removed: [], reset: true });
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

test("超过 800 张按最近使用顺序淘汰并释放 URL", async () => {
  for (let i = 0; i < 800; i++) await acquireThumb(page(i)).result;
  expect(await acquireThumb(page(0)).result).toBe("blob:1");
  expect(URL.revokeObjectURL).not.toHaveBeenCalled();
  await acquireThumb(page(800)).result;
  expect(URL.revokeObjectURL).toHaveBeenCalledExactlyOnceWith("blob:2");
  expect(await acquireThumb(page(1)).result).toBe("blob:802");
});

test("资料库更新和移除只清理对应作品，重置清空全部", async () => {
  vi.stubGlobal("isTauri", true);
  await startThumbCache();
  vi.stubGlobal("isTauri", false);
  const notify = events.notify!;
  const empty = { added: [], updated: [], removed: [], reset: false };
  for (const id of [1, 2, 3]) await acquireThumb(page(0, id)).result;
  notify({ ...empty, updated: [1], removed: [2] });
  expect(URL.revokeObjectURL).toHaveBeenCalledTimes(2);
  expect(await acquireThumb(page(0, 3)).result).toBe("blob:3");
  expect(await acquireThumb(page(0)).result).toBe("blob:4");
  notify({ ...empty, reset: true });
  expect(URL.revokeObjectURL).toHaveBeenCalledTimes(4);
});

test("显示和预加载共用在途读取，换尺寸或修订号重新读取", async () => {
  const first = acquireThumb(page(0));
  const second = acquireThumb(page(0));
  first.release();
  expect(await second.result).toBe(await first.result);
  await acquireThumb({ ...page(0), size: 86 }).result;
  await acquireThumb({ ...page(0), src: "/page/1/0?v=2" }).result;
  expect(fetch).toHaveBeenCalledTimes(3);
});

test("WebView 仅解码一次，复用后端缩略图 URL", async () => {
  writeUiPref("diag.perfEnabled", "true");
  vi.stubGlobal("isTauri", true);
  const decode = vi.fn(async () => {});
  const removed = vi.fn();
  let loadOnSet = true;
  let finishLoading: (() => void) | undefined;
  vi.stubGlobal(
    "Image",
    class {
      naturalWidth = 1000;
      naturalHeight = 1500;
      onload: (() => void) | null = null;
      set src(_value: string) {
        finishLoading = () => this.onload?.();
        if (loadOnSet) finishLoading();
      }
      decode = decode;
      removeAttribute() {
        removed(this.onload);
      }
    },
  );
  const drawImage = vi.fn();
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({
    drawImage,
  } as unknown as CanvasRenderingContext2D);
  vi.spyOn(HTMLCanvasElement.prototype, "toDataURL").mockReturnValue(
    "data:image/webp;base64,AAAA",
  );
  const first = await acquireThumb(page(0)).result;
  expect(await acquireThumb(page(0)).result).toBe(first);
  expect(decode).toHaveBeenCalledTimes(1);
  expect(JSON.parse(buildPerfSummary())).toMatchObject({
    counts: { cacheHits: 1, cacheMisses: 1, cancels: 0 },
    decodeMs: { count: 1 },
    fetchMs: { count: 1 },
    queueMs: { count: 1 },
  });
  writeUiPref("diag.perfEnabled", "false");
  await acquireThumb(page(1)).result;
  await acquireThumb(page(1)).result;
  expect(JSON.parse(buildPerfSummary())).toMatchObject({
    counts: { cacheHits: 1, cacheMisses: 1 },
    decodeMs: { count: 1 },
  });
  writeUiPref("diag.perfEnabled", "true");
  loadOnSet = false;
  const inFlight = acquireThumb(page(2)).result;
  resetPerfStats();
  finishLoading!();
  await inFlight;
  expect(JSON.parse(buildPerfSummary())).toMatchObject({
    fetchMs: { count: 0 },
    decodeMs: { count: 0 },
  });
  expect(removed).toHaveBeenLastCalledWith(null);
  expect(first).toBe(page(0).src);
  expect(drawImage).not.toHaveBeenCalled();
  expect(HTMLCanvasElement.prototype.toDataURL).not.toHaveBeenCalled();
  expect(fetch).not.toHaveBeenCalled();
});

test("最后一个使用者释放才统计取消，关闭后不增长", async () => {
  for (const value of ["true", "false"] as const) {
    writeUiPref("diag.perfEnabled", value);
    const a = acquireThumb(page(1)),
      b = acquireThumb(page(1));
    a.release();
    if (value === "true")
      expect(JSON.parse(buildPerfSummary()).counts.cancels).toBe(0);
    b.release();
    await expect(a.result).rejects.toBeDefined();
    expect(JSON.parse(buildPerfSummary()).counts.cancels).toBe(1);
  }
});

test("共享四个名额，可见页插队，暂停取消在途，恢复仅重启仍需要的页", async () => {
  const active = new Set<AbortSignal>();
  const calls: string[] = [];
  const finish: Array<() => void> = [];
  vi.stubGlobal(
    "fetch",
    (src: string, { signal }: { signal: AbortSignal }) =>
      new Promise((resolve) => {
        calls.push(src);
        active.add(signal);
        signal.addEventListener("abort", () => active.delete(signal));
        finish.push(() => {
          active.delete(signal);
          resolve({ ok: true, blob: async () => new Blob() });
        });
      }),
  );
  const jobs = Array.from({ length: 6 }, (_, i) =>
    acquireThumb(page(i), "preload"),
  );
  const visible = acquireThumb(page(6));
  const promoted = acquireThumb(page(5));
  expect(active.size).toBe(4);
  expect(calls).toHaveLength(4);
  finish[0]();
  await jobs[0].result;
  expect(calls[4]).toBe(page(5).src);
  expect(active.size).toBe(4);
  finish[1]();
  await jobs[1].result;
  expect(calls[5]).toBe(page(6).src);
  setThumbLoadingPaused(true);
  expect(active.size).toBe(0);
  const cancelled = jobs[4];
  cancelled.release();
  await expect(cancelled.result).rejects.toMatchObject({ name: "AbortError" });
  expect(calls).toHaveLength(6);
  setThumbLoadingPaused(false);
  expect(active.size).toBe(4);
  expect(calls.slice(6)).toEqual([5, 6, 2, 3].map((i) => page(i).src));
  finish.slice(6).forEach((done) => done());
  await Promise.all(
    [jobs[2], jobs[3], jobs[5], visible, promoted].map((job) => job.result),
  );
  expect(active.size).toBe(0);
});

test("阅读器内摘要仍可加载，离开后仅保留暂停的底层订阅", async () => {
  const requests: { src: string; signal: AbortSignal; finish: () => void }[] =
    [];
  vi.stubGlobal(
    "fetch",
    (src: string, { signal }: { signal: AbortSignal }) =>
      new Promise((resolve) =>
        requests.push({
          src,
          signal,
          finish: () => resolve({ ok: true, blob: async () => new Blob() }),
        }),
      ),
  );
  const detail = acquireThumb(page(0));
  setThumbLoadingPaused(true);
  const preload = acquireThumb(page(1), "preload");
  expect(requests).toHaveLength(1);
  expect(requests[0].signal.aborted).toBe(true);
  const readerSummary = acquireThumb(page(0), "reader");
  expect(readerSummary.result).toBe(detail.result);
  expect(requests).toHaveLength(2);
  expect(requests[1].src).toBe(page(0).src);
  readerSummary.release();
  expect(requests[1].signal.aborted).toBe(true);
  expect(requests).toHaveLength(2);
  setThumbLoadingPaused(false);
  expect(requests.slice(2).map(({ src }) => src)).toEqual([
    page(0).src,
    page(1).src,
  ]);
  requests.forEach(({ finish }) => finish());
  await Promise.all([detail.result, preload.result]);
});
