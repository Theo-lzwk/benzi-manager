import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { sampleDesktop, sampleLibrary, samplePrefix } from "../mocks/desktop";
import { spyWindowInvoke } from "../ipc/spyWindowInvoke";
import type { IpcError, SwitchTicket } from "../ipc";

const target = "b".repeat(32);
const next = { ...sampleLibrary, libraryUid: target, selectionEpoch: "2" };
const busy: IpcError = {
  code: "busy",
  message: "等待旧库写入",
  detail: null,
  retryable: true,
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((ok, fail) => {
    resolve = ok;
    reject = fail;
  });
  return { promise, resolve, reject };
}

beforeEach(async () => {
  vi.resetModules();
  const { bindDesktop } = await import("../ipc/desktop");
  bindDesktop(sampleDesktop);
  vi.spyOn(window.location, "reload").mockImplementation(() => {});
});
afterEach(async () => {
  const { retireDesktop } = await import("../ipc/desktop");
  retireDesktop();
  document.body.style.visibility = "";
  document.body.inert = false;
  delete document.documentElement.dataset.opening;
  delete document.documentElement.dataset.theme;
  sessionStorage.clear();
  vi.restoreAllMocks();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  clearMocks();
  localStorage.clear();
});

test("保存取消或失败不准备，准备失败保留原选择和输入", async () => {
  const { switchLibrary } = await import("./librarySwitch");
  const { commands } = await import("../ipc");
  const invoke = vi.fn((name: string) => {
    if (name === "library_prepare") throw busy;
    return null;
  });
  mockIPC(invoke);
  await expect(switchLibrary(target, async () => false)).resolves.toBe(false);
  await expect(
    switchLibrary(target, async () => {
      throw busy;
    }),
  ).rejects.toEqual(busy);
  expect(invoke).not.toHaveBeenCalled();
  await expect(switchLibrary(target, async () => true)).rejects.toEqual(busy);
  expect(document.documentElement.hasAttribute("data-opening")).toBe(false);
  expect(invoke).toHaveBeenCalledTimes(1);
  await commands.workSetNotes({ workId: 1, notes: "重试" });
  expect(invoke).toHaveBeenLastCalledWith("work_set_notes", {
    args: { workId: 1, notes: "重试" },
  });
  expect(document.body.inert).toBe(false);
  expect(window.location.reload).not.toHaveBeenCalled();
});

test.each([false, true])(
  "重载前过渡只暂存明暗，拒绝存储也必须换代 %s",
  async (denied) => {
    const { switchLibrary } = await import("./librarySwitch");
    const { documentClosed } = await import("../ipc/desktop");
    if (denied)
      vi.spyOn(sessionStorage, "setItem").mockImplementation(() => {
        throw new Error("存储不可用");
      });
    const html = document.documentElement;
    html.dataset.theme = "light";
    const phases: [string, boolean][] = [];
    mockIPC((cmd) => {
      phases.push([cmd, html.hasAttribute("data-opening")]);
      return cmd === "library_prepare" ? { ticket: "1" } : next;
    });
    await expect(switchLibrary(target, async () => true)).resolves.toBe(true);
    expect(phases).toEqual([
      ["library_prepare", false],
      ["library_commit", true],
    ]);
    expect(html.hasAttribute("data-opening")).toBe(true);
    expect(documentClosed.aborted).toBe(true);
    expect(window.location.reload).toHaveBeenCalledOnce();
    expect(sessionStorage.getItem("benzi.openingTheme")).toBe(
      denied ? null : "light",
    );
  },
);

test("已排队的两次设置依次完成后才准备，后续写入和迟到响应都不能跟随新库", async () => {
  const { switchLibrary } = await import("./librarySwitch");
  const { updateSettings } = await import("../app/settingsStorage");
  const { writeUiPref } = await import("./uiPrefs");
  const { commands } = await import("../ipc");
  const { createLibraryMock } = await import("../mocks/libraryMock");
  const mock = createLibraryMock(1);
  const saving = deferred<null>();
  const preparing = deferred<SwitchTicket>();
  const reading = deferred<null>();
  const invoke = vi.fn((name: string, args?: Parameters<typeof mock>[1]) => {
    if (name === "settings_set") return saving.promise;
    if (name === "library_prepare") return preparing.promise;
    if (name === "library_commit") return next;
    if (name === "work_get") return reading.promise;
    return mock(name, args);
  });
  mockIPC(invoke);
  const native = spyWindowInvoke();
  const result = commands.workGet({ workId: 1 });
  const oldCallback = () => commands.progressSet({ editionId: 1, page: 2 });
  const first = updateSettings((value) => value);
  const second = updateSettings((value) => value);
  const chosen = switchLibrary(target, async () => true);
  await vi.waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("settings_set", expect.anything()),
  );
  expect(invoke.mock.calls.map(([name]) => name)).toEqual([
    "work_get",
    "settings_get",
    "settings_set",
  ]);
  saving.resolve(null);
  await Promise.all([first, second]);
  await vi.waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("library_prepare", {
      args: { libraryUid: target },
    }),
  );
  expect(invoke.mock.calls.map(([name]) => name)).toEqual([
    "work_get",
    "settings_get",
    "settings_set",
    "settings_get",
    "settings_set",
    "library_prepare",
  ]);
  expect(document.body.inert).toBe(true);
  await expect(oldCallback()).rejects.toMatchObject({ code: "cancelled" });
  writeUiPref("theme", "light");
  expect(localStorage.getItem(samplePrefix + "theme")).toBeNull();
  preparing.resolve({ ticket: "42" });
  await expect(chosen).resolves.toBe(true);
  expect(window.location.reload).toHaveBeenCalledOnce();
  reading.resolve(null);
  await expect(result).rejects.toMatchObject({ code: "cancelled" });
  await expect(oldCallback()).rejects.toMatchObject({ code: "cancelled" });
  expect(invoke).toHaveBeenLastCalledWith("library_commit", {
    args: { ticket: "42" },
  });
  for (const [, , options] of native.mock.calls)
    expect(options).toEqual({
      headers: { "x-benzi-context": JSON.stringify(sampleLibrary) },
    });
});

test("保存队列失败中止切换，允许在原库重试", async () => {
  const { switchLibrary } = await import("./librarySwitch");
  const { trackWrite } = await import("./pendingWrites");
  const { activeLibrary } = await import("../ipc/desktop");
  const saving = deferred<void>();
  trackWrite(saving.promise);
  const invoke = vi.fn();
  mockIPC(invoke);
  const save = vi.fn(async () => true);
  const switchTask = switchLibrary(target, save);
  await vi.waitFor(() => expect(save).toHaveBeenCalledOnce());
  saving.reject(busy);
  await expect(switchTask).rejects.toEqual(busy);
  expect(invoke).not.toHaveBeenCalled();
  expect(activeLibrary()).toEqual(sampleLibrary);
  expect(document.body.inert).toBe(false);
});

test("队列先失败时等待现场保存收尾，后一次切换不抢先准备", async () => {
  const { switchLibrary } = await import("./librarySwitch");
  const { trackWrite } = await import("./pendingWrites");
  const writing = deferred<void>();
  const scene = deferred<boolean>();
  trackWrite(writing.promise);
  const save = vi.fn(() => scene.promise);
  const invoke = vi.fn();
  mockIPC(invoke);
  const first = switchLibrary(target, save);
  const assertion = expect(first).rejects.toEqual(busy);
  await vi.waitFor(() => expect(save).toHaveBeenCalledOnce());
  const cancel = vi.fn(async () => false);
  writing.reject(busy);
  const second = switchLibrary("c".repeat(32), cancel);
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(cancel).not.toHaveBeenCalled();
  scene.resolve(true);
  await assertion;
  expect(await second).toBe(false);
  expect(cancel).toHaveBeenCalledOnce();
  expect(invoke).not.toHaveBeenCalled();
});

test.each(["准备失败", "提交失败", "取消", "成功"])(
  "切换%s 后只在原选择恢复同代通知和在途回执，写入不重发",
  async (outcome) => {
    const { switchLibrary } = await import("./librarySwitch");
    const { commands, EVENTS, onEvent } = await import("../ipc");
    const { invoke: emit } = await import("@tauri-apps/api/core");
    const { emitMockEvent } = await import("../ipc/mockEvents");
    const { defaultLibraryQuery } = await import("./uiPrefs");
    const { createLibraryMock } = await import("../mocks/libraryMock");
    const mock = createLibraryMock(2);
    const prepared = deferred<SwitchTicket>();
    const response = deferred<void>();
    const failure: IpcError = { ...busy, code: "conflict", retryable: false };
    const invoke = vi.fn(
      async (name: string, payload?: Parameters<typeof mock>[1]) => {
        if (name === "library_prepare") return prepared.promise;
        if (name === "library_commit") {
          if (outcome === "提交失败") throw failure;
          return next;
        }
        if (name === "library_cancel") return null;
        if (name === "progress_set") return response.promise;
        if (name === "library_query") await response.promise;
        if (name === "work_get") {
          await response.promise;
          throw failure;
        }
        return mock(name, payload);
      },
    );
    mockIPC(invoke, { shouldMockEvents: true });
    const received: string[] = [];
    await onEvent(EVENTS.libraryChanged, ({ updated }) =>
      received.push("作品" + updated[0]),
    );
    const removed = vi.fn();
    const unsubscribe = await onEvent(EVENTS.libraryChanged, removed);
    const close = vi.fn();
    await onEvent(EVENTS.appCloseRequested, close);
    const results = vi.fn();
    const pending = Promise.allSettled([
      commands.libraryQuery(defaultLibraryQuery),
      commands.progressSet({ editionId: 1, page: 1 }),
      commands.workGet({ workId: 1 }),
    ]).then(results);
    const signal = new AbortController();
    const task = switchLibrary(target, async () => true, signal.signal);
    await vi.waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("library_prepare", expect.anything()),
    );
    // 监听建立和回执都可能跨越准备阶段。
    await onEvent(EVENTS.jobsSummary, ({ running }) =>
      received.push("任务" + running),
    );
    const changed = { added: [], updated: [1], removed: [], reset: false };
    await emitMockEvent(EVENTS.libraryChanged, changed);
    await emitMockEvent(EVENTS.appCloseRequested, null);
    const jobs = await mock("jobs_summary");
    await emit("plugin:event|emit", {
      event: EVENTS.jobsSummary,
      payload: { context: sampleLibrary, payload: jobs },
    });
    await emit("plugin:event|emit", {
      event: EVENTS.libraryChanged,
      payload: {
        context: { ...sampleLibrary, dataGeneration: "2" },
        payload: changed,
      },
    });
    await emitMockEvent(EVENTS.libraryChanged, { ...changed, updated: [2] });
    unsubscribe();
    response.resolve();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(results).not.toHaveBeenCalled();
    expect(received).toEqual([]);
    expect(close).toHaveBeenCalledOnce();
    if (outcome === "取消") signal.abort();
    if (outcome === "准备失败") prepared.reject(failure);
    else prepared.resolve({ ticket: "1" });
    if (outcome.endsWith("失败")) await expect(task).rejects.toEqual(failure);
    else await expect(task).resolves.toBe(outcome === "成功");
    await pending;
    expect(removed).not.toHaveBeenCalled();
    expect(
      invoke.mock.calls.filter(([name]) => name === "progress_set"),
    ).toHaveLength(1);
    expect(
      invoke.mock.calls.filter(([name]) => name === "library_query"),
    ).toHaveLength(1);
    if (outcome === "成功") {
      expect(received).toEqual([]);
      expect(results.mock.calls[0][0]).toMatchObject(
        Array.from({ length: 3 }, () => ({
          status: "rejected",
          reason: { code: "cancelled" },
        })),
      );
    } else {
      expect(received).toEqual(["作品1", "任务0", "作品2"]);
      expect(results.mock.calls[0][0]).toMatchObject([
        { status: "fulfilled", value: { ids: expect.any(Array) } },
        { status: "fulfilled" },
        { status: "rejected", reason: failure },
      ]);
    }
  },
);

test.each([false, true])(
  "防抖、轮询与已打开的目录选择仅恢复原选择，不补写新命令，提交=%s",
  async (commit) => {
    const { switchLibrary } = await import("./librarySwitch");
    const { commands, pickFolder } = await import("../ipc");
    const { defaultLibraryQuery } = await import("./uiPrefs");
    const prepared = deferred<SwitchTicket>();
    const directory = deferred<string>();
    const invoke = vi.fn((name: string) => {
      if (name === "library_prepare") return prepared.promise;
      if (name === "library_commit") return next;
      if (name === "plugin:dialog|open") return directory.promise;
      return null;
    });
    mockIPC(invoke);
    const chosen = vi.fn();
    const folder = pickFolder().then(chosen);
    const signal = new AbortController();
    const task = switchLibrary(target, async () => true, signal.signal);
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(2));
    const results = Promise.allSettled([
      folder,
      commands.searchAssist({ text: "合成", limit: 8 }),
      commands.libraryFacets(defaultLibraryQuery),
      commands.tagsList({ namespace: null, prefix: null, limit: 8 }),
      commands.localImportProgress(),
      commands.localImportStatus(),
    ]);
    directory.resolve("synthetic");
    await expect(
      commands.progressSet({ editionId: 1, page: 2 }),
    ).rejects.toMatchObject({ code: "cancelled" });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(chosen).not.toHaveBeenCalled();
    expect(invoke).toHaveBeenCalledTimes(2);
    if (!commit) signal.abort();
    prepared.resolve({ ticket: "1" });
    await expect(task).resolves.toBe(commit);
    const values = await results;
    expect(
      values.every(
        (value) => value.status === (commit ? "rejected" : "fulfilled"),
      ),
    ).toBe(true);
    expect(chosen).toHaveBeenCalledTimes(commit ? 0 : 1);
    expect(invoke.mock.calls.map(([name]) => name)).toEqual([
      "plugin:dialog|open",
      "library_prepare",
      ...(commit
        ? ["library_commit"]
        : [
            "library_cancel",
            "search_assist",
            "library_facets",
            "tags_list",
            "local_import_progress",
            "local_import_status",
          ]),
    ]);
  },
);

test.each([false, true])(
  "延迟列表、视口、筛选和缩略图仅在原库解冻后补发，提交=%s",
  async (commit) => {
    const { switchLibrary } = await import("./librarySwitch");
    const { LibraryStore } = await import("./libraryStore");
    const { defaultLibraryQuery, writeLibraryQuery, readLibraryQuery } =
      await import("./uiPrefs");
    const { acquireThumb } = await import("../components/thumbCache");
    const prepared = deferred<SwitchTicket>();
    const previous = deferred<void>();
    const invoke = vi.fn((name: string) => {
      if (name === "library_prepare") return prepared.promise;
      if (name === "library_commit") return next;
      if (name === "library_cards") return [];
      return null;
    });
    mockIPC(invoke);
    const fetcher = vi
      .fn()
      .mockResolvedValue({ ok: true, blob: async () => new Blob() });
    vi.stubGlobal("fetch", fetcher);
    vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:synthetic");
    vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    const report = vi.fn();
    const store = new LibraryStore(report);
    store.watchSelection();
    const stale = vi.fn(async () => {});
    const latest = vi.fn(async () => {});
    store.scheduleQuery(defaultLibraryQuery, () => previous.promise);
    store.scheduleQuery(defaultLibraryQuery, stale);
    const signal = new AbortController();
    const task = switchLibrary(target, async () => true, signal.signal);
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledOnce());
    store.scheduleQuery(defaultLibraryQuery, latest);
    previous.resolve();
    store.setViewport([1]);
    store.setViewport([2]);
    store.ensure([2]);
    store.ensure([2]);
    writeLibraryQuery({ ...defaultLibraryQuery, text: "延迟搜索" }, []);
    const thumb = acquireThumb({ src: "synthetic", size: 128 });
    const done = commit
      ? expect(thumb.result).rejects.toMatchObject({ name: "AbortError" })
      : expect(thumb.result).resolves.toBe("blob:synthetic");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(latest).not.toHaveBeenCalled();
    expect(invoke).toHaveBeenCalledOnce();
    expect(fetcher).not.toHaveBeenCalled();
    expect(readLibraryQuery().text).toBeNull();
    if (!commit) signal.abort();
    prepared.resolve({ ticket: "1" });
    await expect(task).resolves.toBe(commit);
    await done;
    expect(report).not.toHaveBeenCalled();
    expect(stale).not.toHaveBeenCalled();
    expect(latest).toHaveBeenCalledTimes(commit ? 0 : 1);
    expect(fetcher).toHaveBeenCalledTimes(commit ? 0 : 1);
    expect(
      invoke.mock.calls.filter(([name]) => name === "library_cards"),
    ).toHaveLength(commit ? 0 : 1);
    expect(
      invoke.mock.calls.filter(([name]) => name === "covers_set_viewport"),
    ).toEqual(
      commit ? [] : [["covers_set_viewport", { args: { editionIds: [2] } }]],
    );
    if (commit)
      expect(localStorage.getItem(samplePrefix + "libraryQuery")).toBeNull();
    else expect(readLibraryQuery().text).toBe("延迟搜索");
  },
);

test("快速连选仅最后一张票据可提交，撤销和中止都释放对应准备", async () => {
  const { switchLibrary } = await import("./librarySwitch");
  const first = deferred<SwitchTicket>();
  const abort = new AbortController();
  const invoke = vi.fn((name: string, payload?: unknown) => {
    if (name === "library_prepare") {
      const libraryUid = (payload as { args: { libraryUid: string } }).args
        .libraryUid;
      if (libraryUid === target) return first.promise;
      if (libraryUid === "c".repeat(32)) {
        abort.abort();
        return { ticket: "2" };
      }
      return { ticket: "3" };
    }
    if (name === "library_commit")
      return { ...next, libraryUid: "d".repeat(32) };
    return null;
  });
  mockIPC(invoke);
  const a = switchLibrary(target, async () => true);
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledOnce());
  const b = switchLibrary("c".repeat(32), async () => true, abort.signal);
  first.resolve({ ticket: "1" });
  await expect(a).resolves.toBe(false);
  await expect(b).resolves.toBe(false);
  expect(document.documentElement.hasAttribute("data-opening")).toBe(false);
  expect(
    invoke.mock.calls.filter(([name]) => name === "library_cancel"),
  ).toEqual([
    ["library_cancel", { args: { ticket: "1" } }],
    ["library_cancel", { args: { ticket: "2" } }],
  ]);
  expect(window.location.reload).not.toHaveBeenCalled();
  await expect(switchLibrary("d".repeat(32), async () => true)).resolves.toBe(
    true,
  );
  expect(
    invoke.mock.calls.filter(([name]) => name === "library_commit"),
  ).toEqual([["library_commit", { args: { ticket: "3" } }]]);
});

test.each([false, true])(
  "旧图片请求占用写入时有界重试，超时=%s",
  async (timeout) => {
    vi.useFakeTimers();
    const { switchLibrary } = await import("./librarySwitch");
    const { activeLibrary } = await import("../ipc/desktop");
    let attempts = 0;
    const covered: boolean[] = [];
    const invoke = vi.fn((name: string) => {
      if (name === "library_prepare") return { ticket: "42" };
      if (name === "library_commit") {
        attempts++;
        covered.push(document.documentElement.hasAttribute("data-opening"));
        if (timeout || attempts < 3) throw busy;
        return next;
      }
      return null;
    });
    mockIPC(invoke);
    const task = switchLibrary(target, async () => true);
    const assertion = timeout
      ? expect(task).rejects.toEqual(busy)
      : expect(task).resolves.toBe(true);
    await vi.advanceTimersByTimeAsync(3000);
    await assertion;
    expect(attempts).toBe(timeout ? 9 : 3);
    expect(covered.every(Boolean)).toBe(true);
    expect(document.documentElement.hasAttribute("data-opening")).toBe(
      !timeout,
    );
    if (timeout) {
      expect(invoke).toHaveBeenLastCalledWith("library_cancel", {
        args: { ticket: "42" },
      });
      expect(window.location.reload).not.toHaveBeenCalled();
      expect(document.body.inert).toBe(false);
      expect(document.body.style.visibility).toBe("");
      expect(activeLibrary()).toEqual(sampleLibrary);
    } else expect(window.location.reload).toHaveBeenCalledOnce();
  },
);

test("提交后取消缩略图和预读、释放缓存并停止旧备份轮询", async () => {
  vi.useFakeTimers();
  const { switchLibrary } = await import("./librarySwitch");
  const { acquireThumb, watchPreload } =
    await import("../components/thumbCache");
  const { startBackups } = await import("../app/backupPreferences");
  const invoke = vi.fn((name: string) => {
    if (name === "backup_startup") return { preferences: null, failed: false };
    if (name === "library_prepare") return { ticket: "42" };
    if (name === "library_commit") return next;
    return null;
  });
  mockIPC(invoke);
  await startBackups();
  const release = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
  vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:sample");
  const stop = vi.fn();
  const response = deferred<Response>();
  const fetcher = vi
    .fn()
    .mockResolvedValueOnce({ ok: true, blob: async () => new Blob() })
    .mockReturnValue(response.promise);
  vi.stubGlobal("fetch", fetcher);
  const first = { src: "test", workId: 1, size: 128 };
  await acquireThumb(first).result;
  watchPreload(1, stop);
  const reading = acquireThumb({ ...first, src: "pending" });
  const cancelled = expect(reading.result).rejects.toMatchObject({
    name: "AbortError",
  });
  await switchLibrary(target, async () => true);
  await cancelled;
  expect(fetcher.mock.calls[1][1].signal.aborted).toBe(true);
  expect(stop).toHaveBeenCalledOnce();
  expect(release).toHaveBeenCalledWith("blob:sample");
  expect(vi.getTimerCount()).toBe(0);
  localStorage.setItem(samplePrefix + "theme", "light");
  await vi.advanceTimersByTimeAsync(20000);
  expect(invoke.mock.calls.map(([name]) => name)).toEqual([
    "backup_startup",
    "backup_preferences",
    "library_prepare",
    "library_commit",
  ]);
});
