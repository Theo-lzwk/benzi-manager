import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { EVENTS, type AppInfo } from "../ipc";
import { emitMockEvent } from "../ipc/mockEvents";
import { createLibraryMock } from "../mocks/libraryMock";
import { sampleLibrary } from "../mocks/desktop";
import { preparePreview, withDeparture } from "../state/departure";

let lifetime: AbortController;
const prefKey = "benzi.ui.closeAction";

afterEach(() => {
  lifetime.abort();
  cleanup();
  clearMocks();
  localStorage.clear();
  vi.useRealTimers();
});

function setup(overrides?: (name: string) => unknown) {
  lifetime = new AbortController();
  const mock = createLibraryMock(8, lifetime.signal);
  const invoke = vi.fn(
    (name: string, payload?: Parameters<typeof mock>[1]) =>
      overrides?.(name) ?? mock(name, payload),
  );
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  return invoke;
}

const requestClose = () =>
  act(() => emitMockEvent(EVENTS.appCloseRequested, null));
const closeDialog = () => screen.getByRole("dialog", { name: "关闭窗口时" });

test.each(["tray", "exit"] as const)(
  "关窗偏好 %s 直接发送命令",
  async (action) => {
    localStorage.setItem(prefKey, action);
    const invoke = setup();
    await requestClose();
    expect(invoke).toHaveBeenCalledWith("app_window_close", {
      args: { action },
    });
    expect(screen.queryByRole("dialog", { name: "关闭窗口时" })).toBeNull();
    expect(invoke.mock.calls.some(([name]) => name === "progress_set")).toBe(
      false,
    );
  },
);

test("非法偏好回退为询问，取消不保存，记住选择后按偏好直接处理", async () => {
  localStorage.setItem(prefKey, "invalid");
  const invoke = setup();
  await requestClose();
  fireEvent.click(
    within(closeDialog()).getByRole("checkbox", { name: "记住我的选择" }),
  );
  await act(async () =>
    fireEvent.click(
      within(closeDialog()).getByRole("button", { name: "取消" }),
    ),
  );
  expect(localStorage.getItem(prefKey)).toBe("invalid");

  await requestClose();
  const checkbox =
    within(closeDialog()).getByRole<HTMLInputElement>("checkbox");
  expect(checkbox.checked).toBe(false);
  fireEvent.click(checkbox);
  await act(async () =>
    fireEvent.click(
      within(closeDialog()).getByRole("button", { name: "最小化到托盘" }),
    ),
  );
  expect(localStorage.getItem(prefKey)).toBe("tray");
  await requestClose();
  expect(
    invoke.mock.calls.filter(([name]) => name === "app_window_close"),
  ).toEqual([
    ["app_window_close", { args: { action: "cancel" } }],
    ["app_window_close", { args: { action: "tray" } }],
    ["app_window_close", { args: { action: "tray" } }],
  ]);
});

test("按 Esc 关闭询问弹窗时向后端回复取消", async () => {
  const invoke = setup();
  await requestClose();
  // 原生 dialog 用 cancel 事件通知 Escape。
  await act(async () =>
    fireEvent(closeDialog(), new Event("cancel", { cancelable: true })),
  );
  expect(invoke).toHaveBeenCalledWith("app_window_close", {
    args: { action: "cancel" },
  });
  expect(screen.queryByRole("dialog", { name: "关闭窗口时" })).toBeNull();
  await requestClose();
  expect(closeDialog()).toBeTruthy();
});

test.each(["保存完成", "等待超时", "再次关窗"])(
  "打开阅读器时先保存当前页，再退出（%s）",
  async (scenario) => {
    localStorage.setItem(prefKey, "exit");
    let finishSave: (result: null) => void = () => undefined;
    const save = new Promise<null>((resolve) => {
      finishSave = resolve;
    });
    const invoke = setup((name) =>
      name === "progress_set" ? save : undefined,
    );
    // 只比较关窗相关的命令，阅读器的预读等 IPC 可以独立完成。
    const closeCalls = () =>
      invoke.mock.calls.filter(
        ([name]) => name === "progress_set" || name === "app_window_close",
      );
    fireEvent.click(await screen.findByText("サンプル作品 00001"));
    const drawer = await screen.findByRole("dialog", { name: "作品摘要" });
    fireEvent.click(
      await within(drawer).findByRole("button", { name: "阅读" }),
    );
    const reader = await screen.findByRole("dialog", { name: "查看器" });
    await within(reader).findByRole("slider");
    vi.useFakeTimers();
    fireEvent.keyDown(within(reader).getByRole("button", { name: "关闭" }), {
      key: "ArrowRight",
    });
    await requestClose();
    expect(invoke).toHaveBeenCalledWith("progress_set", {
      args: { editionId: 1, page: 1 },
    });
    const wait = scenario === "再次关窗" ? 200 : 999;
    await act(() => vi.advanceTimersByTimeAsync(wait));
    expect(
      invoke.mock.calls.some(([name]) => name === "app_window_close"),
    ).toBe(false);
    expect(
      invoke.mock.calls.filter(([name]) => name === "progress_set"),
    ).toHaveLength(1);
    if (scenario === "保存完成") await act(async () => finishSave(null));
    else if (scenario === "再次关窗") await requestClose();
    else await act(() => vi.advanceTimersByTimeAsync(1));
    expect(closeCalls()).toEqual([
      ["progress_set", { args: { editionId: 1, page: 1 } }],
      ["app_window_close", { args: { action: "exit" } }],
    ]);
    if (scenario === "再次关窗") {
      await act(async () => finishSave(null));
      await act(() => vi.advanceTimersByTimeAsync(1000));
      expect(
        invoke.mock.calls.filter(([name]) => name === "app_window_close"),
      ).toHaveLength(1);
    }
  },
);

test("阅读器内菜单接收 Tab、方向键和 Esc，进度失败阻止切库和退出", async () => {
  localStorage.setItem(prefKey, "exit");
  const invoke = setup((name) => {
    if (name === "libraries_list")
      return {
        revision: "1",
        context: sampleLibrary,
        startup: "last",
        lastUid: null,
        libraries: [sampleLibrary.libraryUid, "b".repeat(32)].map(
          (libraryUid, i) => ({
            ...sampleLibrary,
            libraryUid,
            order: i,
            workCount: "8",
            offline: false,
            unavailable: null,
            appearance: {
              displayName: i ? "第二库" : "第一库",
              icon: "book",
              preset: "doujin",
              theme: null,
            },
          }),
        ),
      };
    if (name === "progress_set")
      throw {
        code: "busy",
        message: "写入失败",
        detail: null,
        retryable: true,
      };
  });
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  const drawer = await screen.findByRole("dialog", { name: "作品摘要" });
  fireEvent.click(await within(drawer).findByRole("button", { name: "阅读" }));
  const reader = within(await screen.findByRole("dialog", { name: "查看器" }));
  const slider = await reader.findByRole<HTMLInputElement>("slider");
  const page = slider.value;
  const menu = reader.getByRole("button", { name: "切换资料库" });
  fireEvent.keyDown(document.activeElement!, { key: "Tab" });
  expect(document.activeElement).toBe(menu);
  fireEvent.click(menu);
  const next = await reader.findByRole("menuitemradio", { name: "第二库" });
  fireEvent.keyDown(next, { key: "ArrowRight" });
  fireEvent.keyDown(next, { key: "a" });
  fireEvent.keyDown(next, { key: "Escape" });
  expect(slider.value).toBe(page);
  expect(document.activeElement).toBe(menu);
  expect(reader.queryByRole("menu")).toBeNull();
  fireEvent.click(menu);
  fireEvent.click(await reader.findByRole("menuitemradio", { name: "第二库" }));
  await reader.findByText("阅读进度未保存，请留在当前资料库重试");
  expect(
    invoke.mock.calls.some(
      ([name]) => name === "library_prepare" || name === "ads_mark",
    ),
  ).toBe(false);
  await requestClose();
  expect(invoke).toHaveBeenCalledWith("app_window_close", {
    args: { action: "cancel" },
  });
  expect(invoke).not.toHaveBeenCalledWith("app_window_close", {
    args: { action: "exit" },
  });
});

test("预览前失败留在原阅读器，重试成功卸载阅读器并清除心跳与防抖", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  let rejected = true;
  const invoke = setup((name) => {
    if (name === "progress_set" && rejected)
      throw {
        code: "busy",
        message: "进度保存失败",
        detail: null,
        retryable: true,
      };
  });
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  const drawer = await screen.findByRole("dialog", { name: "作品摘要" });
  fireEvent.click(await within(drawer).findByRole("button", { name: "阅读" }));
  const reader = within(await screen.findByRole("dialog", { name: "查看器" }));
  await reader.findByRole("slider");
  fireEvent.click(reader.getByRole("button", { name: "下一页" }));
  const confirm = vi.fn(async () => {});
  await act(async () => {
    await expect(
      withDeparture(confirm, { requirePreview: true }),
    ).rejects.toThrow("重新预览");
    await expect(preparePreview()).rejects.toThrow("阅读进度未保存");
  });
  expect(confirm).not.toHaveBeenCalled();
  expect(reader.getByRole("slider")).toBeTruthy();
  rejected = false;
  await act(async () => {
    expect(await preparePreview()).toBe(true);
  });
  expect(screen.queryByRole("dialog", { name: "查看器" })).toBeNull();
  await act(async () => {
    await vi.advanceTimersByTimeAsync(21000);
  });
  await act(async () => {
    expect(await withDeparture(confirm, { requirePreview: true })).toBe(true);
  });
  expect(confirm).toHaveBeenCalledTimes(1);
  expect(invoke.mock.calls.filter(([name]) => name === "progress_set")).toEqual(
    [
      ["progress_set", { args: { editionId: 1, page: 1 } }],
      ["progress_set", { args: { editionId: 1, page: 1 } }],
    ],
  );
});

test("设置页可更改关窗偏好，随后收到关窗事件时使用新值", async () => {
  const invoke = setup();
  fireEvent.click(await screen.findByRole("button", { name: "设置" }));
  const group = within(screen.getByRole("group", { name: "关闭窗口时" }));
  expect(group.getAllByRole("radio")).toHaveLength(3);
  expect(
    group.getByRole<HTMLInputElement>("radio", { name: "每次询问" }).checked,
  ).toBe(true);
  fireEvent.click(group.getByRole("radio", { name: "退出" }));
  expect(localStorage.getItem(prefKey)).toBe("exit");
  await requestClose();
  expect(invoke).toHaveBeenCalledWith("app_window_close", {
    args: { action: "exit" },
  });
});

test("数据库过新仍可检查升级", async () => {
  const info = createLibraryMock(0)("app_info") as AppInfo;
  const invoke = setup((name) => {
    if (name === "app_info")
      return {
        ...info,
        services: {
          state: "failed",
          error: {
            code: "db_too_new",
            message: "版本过高",
            detail: null,
            retryable: false,
          },
        },
      };
    if (name === "app_update_install") return true;
    if (name === "app_update_check")
      return {
        status: "available",
        version: "1.2.3",
        currentVersion: "1.0.0",
        installMode: "installed",
      };
  });
  fireEvent.click(await screen.findByText("立即检查更新并升级"));
  await screen.findByText("发现新版本 v1.2.3");
  fireEvent.click(screen.getByText("下载并安装"));
  expect(
    invoke.mock.calls.some(([name]) => name === "app_update_install"),
  ).toBe(true);
  expect(invoke.mock.calls.some(([name]) => name === "app_update_check")).toBe(
    true,
  );
});

test.each([null, "roots.json 里有无法识别的根目录记录：合成  路径"])(
  "启动错误页仅在有详情时显示详情（%s），并提供打开和退出操作",
  async (detail) => {
    const info = createLibraryMock(0)("app_info") as AppInfo;
    const invoke = setup((name) => {
      if (name !== "app_info") return undefined;
      return {
        ...info,
        services: {
          state: "failed",
          error: {
            code: "database",
            message: "示例数据库打不开",
            detail,
            retryable: false,
          },
        },
      } satisfies AppInfo;
    });
    const heading = await screen.findByRole("heading", {
      name: "无法打开数据目录：示例数据库打不开",
    });
    const page = within(heading.closest("section")!);
    const detailRow = page.queryByRole("paragraph");
    if (detail === null) {
      expect(detailRow).toBeNull();
    } else {
      expect(detailRow?.textContent).toBe(detail);
      expect(heading.nextElementSibling).toBe(detailRow);
      expect(detailRow?.style.userSelect).toBe("text");
      expect(detailRow?.style.whiteSpace).toBe("pre-wrap");
    }
    fireEvent.click(page.getByRole("button", { name: "打开数据目录" }));
    fireEvent.click(page.getByRole("button", { name: "退出" }));
    expect(
      invoke.mock.calls.some(([name]) => name === "app_open_data_dir"),
    ).toBe(true);
    expect(invoke).toHaveBeenCalledWith("app_window_close", {
      args: { action: "exit" },
    });
  },
);
