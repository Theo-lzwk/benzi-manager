import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, expect, test, vi } from "vitest";
import {
  commands,
  EVENTS,
  onEvent,
  type IpcError,
  type ThumbReady,
} from "./bindings";
import { call, isIpcError } from "./runtime";

afterEach(clearMocks);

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

  await call("plugin:event|emit", { event: EVENTS.thumbReady, payload });
  expect(handler).toHaveBeenCalledExactlyOnceWith(payload);
  stop();
  await call("plugin:event|emit", { event: EVENTS.thumbReady, payload });
  expect(handler).toHaveBeenCalledTimes(1);
});
