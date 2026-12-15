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
import { acquireThumb, invalidateThumbs } from "./thumbCache";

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

test("WebView 仅解码一次，复用缩小后的 data URL", async () => {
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
  expect(drawImage).toHaveBeenCalledWith(expect.anything(), 0, 0, 224, 336);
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
