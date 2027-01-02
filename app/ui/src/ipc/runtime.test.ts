import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import * as core from "@tauri-apps/api/core";
import { sampleLibrary } from "../mocks/desktop";
import { spyWindowInvoke } from "./spyWindowInvoke";
import { afterEach, expect, test, vi } from "vitest";
import {
  commands,
  EVENTS,
  onEvent,
  type IpcError,
  type ThumbReady,
} from "./bindings";
import { call, isIpcError, syncCaption } from "./runtime";

afterEach(() => {
  vi.restoreAllMocks();
  clearMocks();
});

test("实际 invoke 第三个参数绑定窗口、库和进程，只有启动握手免传", async () => {
  mockIPC(() => null);
  const invoke = spyWindowInvoke();
  await commands.windowBootstrap();
  await commands.librariesList();
  await commands.progressSet({ editionId: 3, page: 0 });
  await commands.appOpenLogs();
  await syncCaption(true);
  const headers = { "x-benzi-context": JSON.stringify(sampleLibrary) };
  expect(invoke.mock.calls).toEqual([
    ["window_bootstrap", {}, undefined],
    ["libraries_list", {}, { headers }],
    ["progress_set", { args: { editionId: 3, page: 0 } }, { headers }],
    ["app_open_logs", {}, { headers }],
    [
      "sync_caption",
      { dark: true, backdrop: "gradient", sharpCorners: false },
      { headers },
    ],
  ]);
  await expect(call("unexpected")).rejects.toMatchObject({ code: "internal" });
  expect(invoke).toHaveBeenCalledTimes(5);
});

test("同步标题栏传递主题及材质，省略时使用渐变", async () => {
  const invoke = vi.fn().mockReturnValueOnce(true).mockReturnValueOnce(false);
  mockIPC(invoke);
  await expect(syncCaption(true, "mica", true)).resolves.toBe(true);
  expect(invoke).toHaveBeenCalledWith("sync_caption", {
    dark: true,
    sharpCorners: true,
    backdrop: "mica",
  });
  await expect(syncCaption(false)).resolves.toBe(false);
  expect(invoke).toHaveBeenCalledWith("sync_caption", {
    dark: false,
    sharpCorners: false,
    backdrop: "gradient",
  });
});

test("外观命令失败或缺少运行环境时不启用透视", async () => {
  mockIPC(() => {
    throw new Error("unsupported");
  });
  await expect(syncCaption(true, "acrylic")).resolves.toBe(false);
  vi.stubGlobal("window", {});
  try {
    await expect(syncCaption(false, "mica")).resolves.toBe(false);
  } finally {
    vi.unstubAllGlobals();
  }
});

test("命令包装把参数放在 args 中", async () => {
  const invoke = vi.fn(() => null);
  mockIPC(invoke);

  await expect(commands.progressSet({ editionId: 3, page: 0 })).resolves.toBe(
    null,
  );
  expect(invoke).toHaveBeenCalledExactlyOnceWith("progress_set", {
    args: { editionId: 3, page: 0 },
  });
});

test("原样传递 IpcError", async () => {
  const failure: IpcError = {
    code: "busy",
    message: "请稍后再试",
    detail: null,
    retryable: true,
  };
  mockIPC(() => {
    throw failure;
  });

  expect(isIpcError(failure)).toBe(true);
  await expect(call("app_info")).rejects.toBe(failure);
});

test.each([
  ["调用失败", "调用失败"],
  [new Error("调用失败"), "Error: 调用失败"],
  [Object.create(null) as object, "无法转换错误详情"],
])("包装未知拒绝值", async (failure, detail) => {
  mockIPC(() => {
    throw failure;
  });

  await expect(call("app_info")).rejects.toEqual({
    code: "internal",
    message: "未知错误",
    detail,
    retryable: false,
  });
});

test("拒绝缺少可空字段或使用未知错误码的对象", () => {
  const failure = { code: "busy", message: "请稍后再试", retryable: true };
  expect(isIpcError(failure)).toBe(false);
  expect(isIpcError({ ...failure, code: "other", detail: null })).toBe(false);
});

test("监听器只接收事件载荷，且可以注销", async () => {
  mockIPC(() => undefined, { shouldMockEvents: true });
  const handler = vi.fn<(payload: ThumbReady) => void>();
  const stop = await onEvent(EVENTS.thumbReady, handler);
  const payload: ThumbReady = { items: [{ editionId: 3, rev: "1a" }] };

  const send = (value: unknown) =>
    core.invoke("plugin:event|emit", {
      event: EVENTS.thumbReady,
      payload: value,
    });
  for (const value of [
    payload,
    null,
    { context: sampleLibrary },
    { context: { ...sampleLibrary, libraryUid: "b".repeat(32) }, payload },
    { context: { ...sampleLibrary, dataGeneration: "2" }, payload },
    { context: { ...sampleLibrary, selectionEpoch: "3" }, payload },
    { context: { ...sampleLibrary, selectionEpoch: 1 }, payload },
  ])
    await send(value);
  expect(handler).not.toHaveBeenCalled();
  await send({ context: sampleLibrary, payload });
  expect(handler).toHaveBeenCalledExactlyOnceWith(payload);
  stop();
  await send({ context: sampleLibrary, payload });
  expect(handler).toHaveBeenCalledTimes(1);
});
