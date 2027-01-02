import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { sampleDesktop, sampleLibrary } from "../mocks/desktop";
import { spyWindowInvoke } from "./spyWindowInvoke";
import type { LibraryContext } from "./bindings";

beforeEach(() => {
  // 模拟一个全新的 WebView 文档，不沿用组件测试的 setupFiles 绑定。
  vi.resetModules();
  mockIPC(() => null, { shouldMockEvents: true });
});
afterEach(() => {
  vi.restoreAllMocks();
  clearMocks();
});

test("真实未初始化文档拒绝业务、管理和图片，显式空选择只允许安全窗口与进程调用", async () => {
  const { commands } = await import("./bindings");
  const { coverUrl } = await import("./protocol");
  const { bindDesktop } = await import("./desktop");
  const native = spyWindowInvoke();
  await expect(commands.appInfo()).rejects.toMatchObject({ code: "cancelled" });
  await expect(commands.librariesList()).rejects.toMatchObject({
    code: "cancelled",
  });
  expect(() => coverUrl(1, "ab")).toThrow();
  expect(native).not.toHaveBeenCalled();
  bindDesktop({ ...sampleDesktop, context: null, legacy: false });
  await expect(
    commands.progressSet({ editionId: 1, page: 2 }),
  ).rejects.toMatchObject({ code: "cancelled" });
  await commands.librariesList();
  await commands.appOpenLogs();
  await commands.appWindowClose({ action: "exit" });
  expect(native.mock.calls).toEqual([
    ["libraries_list", {}, { headers: { "x-benzi-context": "null" } }],
    ["app_open_logs", {}, { headers: { "x-benzi-context": "null" } }],
    [
      "app_window_close",
      { args: { action: "exit" } },
      { headers: { "x-benzi-context": "null" } },
    ],
  ]);
});

test("拒绝漏传、模糊代次、伪造身份、超范围和重复绑定", async () => {
  const { bindDesktop } = await import("./desktop");
  for (const bad of [
    undefined,
    null,
    {},
    { ...sampleLibrary, libraryUid: "A".repeat(32) },
    { ...sampleLibrary, libraryUid: "../" },
    { ...sampleLibrary, dataGeneration: 1 },
    { ...sampleLibrary, dataGeneration: "0" },
    { ...sampleLibrary, selectionEpoch: "01" },
    { ...sampleLibrary, selectionEpoch: "-1" },
    { ...sampleLibrary, selectionEpoch: "18446744073709551616" },
  ]) {
    expect(() =>
      bindDesktop({ ...sampleDesktop, context: bad as LibraryContext }),
    ).toThrow();
  }
  const context = { ...sampleLibrary, selectionEpoch: "18446744073709551615" };
  const bound = bindDesktop({ ...sampleDesktop, context });
  context.selectionEpoch = "2";
  expect(Object.isFrozen(bound.context)).toBe(true);
  expect(bound.context?.selectionEpoch).toBe("18446744073709551615");
  expect(() => bindDesktop(sampleDesktop)).toThrow();
  const native = spyWindowInvoke();
  const { commands } = await import("./bindings");
  await commands.appInfo();
  expect(native).toHaveBeenCalledWith(
    "app_info",
    {},
    {
      headers: { "x-benzi-context": JSON.stringify(bound.context) },
    },
  );
});

test("同号封面页图和缩略图在 A→B→A 与原库换代后都不复用", async () => {
  const urls: string[][] = [];
  for (const context of [
    sampleLibrary,
    { ...sampleLibrary, libraryUid: "b".repeat(32), selectionEpoch: "2" },
    { ...sampleLibrary, selectionEpoch: "3" },
    { ...sampleLibrary, dataGeneration: "2" },
  ]) {
    vi.resetModules();
    const { bindDesktop } = await import("./desktop");
    bindDesktop({ ...sampleDesktop, context });
    const { coverUrl, pageUrl, pageThumbUrl } = await import("./protocol");
    urls.push([
      coverUrl(1, "ab"),
      pageUrl(1, 0, "ab"),
      pageThumbUrl(1, 0, "ab", 128),
    ]);
  }
  for (const index of [0, 1, 2]) {
    expect(new Set(urls.map((row) => row[index])).size).toBe(4);
  }
});
