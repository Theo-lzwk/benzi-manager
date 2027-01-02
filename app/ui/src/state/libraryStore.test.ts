import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, test, vi } from "vitest";
import { type CardsArgs, type WorkCard } from "../ipc";
import { createLibraryMock } from "../mocks/libraryMock";
import { LibraryStore } from "./libraryStore";
import { sampleDesktop } from "../mocks/desktop";

afterEach(clearMocks);

test("退出原文档清空卡片与在途读取，排队查询和视口不再发出", async () => {
  vi.resetModules();
  const { bindDesktop, freezeDesktop, retireDesktop } =
    await import("../ipc/desktop");
  bindDesktop(sampleDesktop);
  const { LibraryStore: BoundStore } = await import("./libraryStore");
  const handler = createLibraryMock(2);
  let blocked = false;
  let finish!: () => void;
  const gate = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const invoke = vi.fn(
    async (name: string, args?: Parameters<typeof handler>[1]) => {
      if (blocked) await gate;
      // 视口响应只模拟请求完成，不启动额外的模拟封面生成定时器。
      if (name === "covers_set_viewport") return null;
      return handler(name, args);
    },
  );
  mockIPC(invoke);
  const report = vi.fn();
  const store = new BoundStore(report);
  const stop = store.watchSelection();
  store.ensure([1]);
  await vi.waitFor(() => expect(store.getCard(1)).toBeDefined());
  blocked = true;
  store.ensure([2]);
  store.setViewport([1]);
  store.setViewport([2]);
  const queued = vi.fn(async () => {});
  const { defaultLibraryQuery } = await import("./uiPrefs");
  freezeDesktop();
  store.scheduleQuery(defaultLibraryQuery, queued);
  retireDesktop();
  stop();
  finish();
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(store.getCard(1)).toBeUndefined();
  expect(store.getCard(2)).toBeUndefined();
  expect(queued).not.toHaveBeenCalled();
  expect(invoke.mock.calls.map(([name]) => name)).toEqual([
    "library_cards",
    "library_cards",
    "covers_set_viewport",
  ]);
  expect(report).not.toHaveBeenCalled();
});

test("滚动重叠且卡片批次未返回时只请求新增 id，每批最多 200", async () => {
  const handler = createLibraryMock(400);
  const batches: CardsArgs["ids"][] = [];
  const resolve: (() => void)[] = [];
  mockIPC((name, payload) => {
    const { ids } = (payload as { args: CardsArgs }).args;
    batches.push(ids);
    return new Promise((finish) =>
      resolve.push(() => finish(handler(name, payload))),
    );
  });
  const report = vi.fn();
  const store = new LibraryStore(report);
  const ids = Array.from({ length: 250 }, (_, index) => index + 1);
  const overlap = Array.from({ length: 250 }, (_, index) => index + 51);
  store.ensure(ids);
  store.ensure(ids);
  store.ensure(overlap);
  expect(batches.map((batch) => batch.length)).toEqual([200, 50, 50]);
  expect(batches.flat()).toEqual(
    Array.from({ length: 300 }, (_, index) => index + 1),
  );
  resolve.forEach((finish) => finish());
  await vi.waitFor(() => expect(store.getCard(300)?.id).toBe(300));
  store.ensure(overlap);
  expect(batches).toHaveLength(3);
  expect(report).not.toHaveBeenCalled();
});

test("缓存保留最近使用的 5000 张卡片，忽略变更前在途请求的陈旧结果", async () => {
  const handler = createLibraryMock(5_010);
  mockIPC(handler);
  const store = new LibraryStore(vi.fn());
  store.ensure(Array.from({ length: 5_000 }, (_, index) => index + 1));
  await vi.waitFor(() => expect(store.getCard(5_000)).toBeTruthy());
  store.ensure([1, 5_001]);
  await vi.waitFor(() => expect(store.getCard(5_001)).toBeTruthy());
  expect(store.getCard(1)).toBeTruthy();
  expect(store.getCard(2)).toBeUndefined();

  let complete: (value: WorkCard[]) => void = () => undefined;
  mockIPC(
    () =>
      new Promise<WorkCard[]>((resolve) => {
        complete = resolve;
      }),
  );
  store.ensure([2]);
  store.invalidate({ added: [], updated: [2], removed: [], reset: false });
  mockIPC(handler);
  store.ensure([2]);
  await vi.waitFor(() => expect(store.getCard(2)?.id).toBe(2));
  const current = store.getCard(2)!;
  complete([{ ...current, title: "旧的示例标题" }]);
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(store.getCard(2)).toBe(current);
});
