import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, screen, waitFor } from "@testing-library/dom";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { sampleDesktop, sampleLibrary, samplePrefix } from "../mocks/desktop";
import { spyWindowInvoke } from "../ipc/spyWindowInvoke";
import type { DesktopBootstrap, IpcError } from "../ipc";

const failure: IpcError = {
  code: "database",
  message: "启动失败",
  detail: null,
  retryable: true,
};

const empty: DesktopBootstrap = {
  ...sampleDesktop,
  context: null,
  legacy: false,
  updateUnavailable: "未验证网络配置，暂不可更新",
};

beforeEach(() => {
  vi.resetModules();
  const root = document.createElement("div");
  root.id = "root";
  document.body.replaceChildren(root);
});

afterEach(async () => {
  const { retireDesktop } = await import("../ipc/desktop");
  retireDesktop();
  await Promise.resolve();
  vi.restoreAllMocks();
  vi.useRealTimers();
  clearMocks();
  localStorage.clear();
  document.body.style.visibility = "";
  document.body.inert = false;
  document.body.replaceChildren();
});

test("同库代次改变仅作废旧现场和引用筛选，保留显示偏好与别库现场", async () => {
  const { bindDesktop } = await import("../ipc/desktop");
  bindDesktop(sampleDesktop);
  const { resetStaleScene } = await import("./desktopStartup");
  const other = samplePrefix.replace(sampleLibrary.libraryUid, "b".repeat(32));
  localStorage.setItem(
    samplePrefix + "libraryQuery",
    JSON.stringify({ rootId: 2 }),
  );
  localStorage.setItem(samplePrefix + "libraryView", "list");
  localStorage.setItem(samplePrefix + "scene.1", "旧现场");
  localStorage.setItem(other + "scene.1", "另一库");
  resetStaleScene("1");
  resetStaleScene("1");
  expect(localStorage.getItem(samplePrefix + "libraryQuery")).toBeTruthy();
  resetStaleScene("2");
  expect(localStorage.getItem(samplePrefix + "libraryQuery")).toBeNull();
  expect(localStorage.getItem(samplePrefix + "scene.1")).toBeNull();
  expect(localStorage.getItem(samplePrefix + "libraryView")).toBe("list");
  expect(localStorage.getItem(other + "scene.1")).toBe("另一库");
});

test("未选库从安全页进入已登记库，原窗口仅传明确空上下文，成功才重载", async () => {
  const reload = vi
    .spyOn(window.location, "reload")
    .mockImplementation(() => {});
  const invoke = vi.fn((name: string) => {
    if (name === "window_bootstrap") return empty;
    if (name === "libraries_list")
      return {
        context: null,
        libraries: [
          {
            ...sampleLibrary,
            appearance: { displayName: "合成书架" },
            unavailable: null,
          },
          {
            libraryUid: "b".repeat(32),
            appearance: { displayName: "错误书架" },
            unavailable: failure,
          },
        ],
      };
    if (name === "library_prepare") return { ticket: "2" };
    if (name === "library_commit") return sampleLibrary;
    return null;
  });
  mockIPC(invoke, { shouldMockEvents: true });
  const native = spyWindowInvoke();
  await import("../main");
  const choose = await screen.findByRole("button", { name: "合成书架" });
  expect(screen.getByRole("button", { name: "错误书架" })).toHaveProperty(
    "disabled",
    true,
  );
  expect(reload).not.toHaveBeenCalled();
  fireEvent.click(choose);
  await vi.waitFor(() => expect(reload).toHaveBeenCalledOnce());
  const options = { headers: { "x-benzi-context": "null" } };
  expect(native).toHaveBeenCalledWith(
    "library_prepare",
    { args: { libraryUid: sampleLibrary.libraryUid } },
    options,
  );
  expect(native).toHaveBeenCalledWith(
    "library_commit",
    { args: { ticket: "2" } },
    options,
  );
  expect(screen.queryByText("合成书架")).toBeNull();
});

test.each(["登记损坏", "窗口无效", "列表错代"])(
  "%s 时展示核验失败原因和恢复指引，不提供无效的选库或重读入口",
  async (reason) => {
    const blocked = {
      ...failure,
      message: "当前窗口不能核实登记",
      detail: reason,
      retryable: false,
    };
    const invoke = vi.fn((name: string) => {
      if (name === "window_bootstrap")
        return reason === "列表错代"
          ? { ...sampleDesktop, fault: failure }
          : { ...empty, fault: reason === "登记损坏" ? blocked : null };
      if (name === "libraries_list") {
        if (reason !== "列表错代") throw blocked;
        return {
          context: { ...sampleLibrary, selectionEpoch: "3" },
          libraries: [
            {
              libraryUid: "b".repeat(32),
              appearance: { displayName: "不可信书架" },
              unavailable: null,
            },
          ],
        };
      }
      return null;
    });
    mockIPC(invoke, { shouldMockEvents: true });
    await import("../main");
    await screen.findByRole("heading", { name: "无法核实资料库列表" });
    screen.getByText(
      reason === "列表错代" ? "资料库列表与当前窗口不匹配" : reason,
    );
    screen.getByText(/修复登记后再启动/);
    expect(
      screen.queryByText(/选择资料库|重新读取资料库|不可信书架|重试/),
    ).toBeNull();
    for (const name of ["打开日志文件夹", "打开数据目录", "退出"])
      fireEvent.click(screen.getByRole("button", { name }));
    expect(invoke).toHaveBeenCalledWith("app_open_logs", {});
    expect(invoke).toHaveBeenCalledWith("app_open_data_dir", {});
    expect(invoke).toHaveBeenCalledWith("app_window_close", {
      args: { action: "exit" },
    });
    expect(invoke.mock.calls.some(([name]) => name === "library_prepare")).toBe(
      false,
    );
  },
);

test("原库启动失败时能从已核验的列表直接进入另一库", async () => {
  const target = {
    ...sampleLibrary,
    libraryUid: "b".repeat(32),
    selectionEpoch: "2",
  };
  const reload = vi
    .spyOn(window.location, "reload")
    .mockImplementation(() => {});
  const invoke = vi.fn((name: string) => {
    if (name === "window_bootstrap")
      return { ...sampleDesktop, fault: failure };
    if (name === "libraries_list")
      return {
        context: sampleLibrary,
        libraries: [
          {
            ...sampleLibrary,
            appearance: { displayName: "原库" },
            unavailable: failure,
          },
          {
            ...target,
            appearance: { displayName: "另一库" },
            unavailable: null,
          },
        ],
      };
    if (name === "library_prepare") return { ticket: "3" };
    if (name === "library_commit") return target;
    return null;
  });
  mockIPC(invoke, { shouldMockEvents: true });
  await import("../main");
  await screen.findByText("选择其他资料库");
  expect(screen.getByRole("button", { name: "原库" })).toHaveProperty(
    "disabled",
    true,
  );
  fireEvent.click(screen.getByRole("button", { name: "另一库" }));
  await vi.waitFor(() => expect(reload).toHaveBeenCalledOnce());
  expect(invoke).toHaveBeenCalledWith("library_prepare", {
    args: { libraryUid: target.libraryUid },
  });
  expect(invoke).not.toHaveBeenCalledWith("backup_startup", {});
});

test("恢复失败时使用原库并提醒，下一次正常启动仍能认领旧偏好", async () => {
  const { createLibraryMock } = await import("../mocks/libraryMock");
  const mock = createLibraryMock(0);
  const invoke = vi.fn((name: string, payload?: Parameters<typeof mock>[1]) => {
    if (name === "backup_startup") return { failed: true, preferences: null };
    return mock(name, payload);
  });
  mockIPC(invoke, { shouldMockEvents: true });
  localStorage.setItem("benzi.ui.theme", "light");
  localStorage.setItem("benzi.ui.app.autoCheckUpdate", "false");
  await import("../main");
  await screen.findByRole("navigation", { name: "主导航" });
  expect(screen.getByText(/备份恢复失败/)).toBeTruthy();
  expect(localStorage.getItem("benzi.ui.theme")).toBe("light");
  expect(
    invoke.mock.calls.some(([name]) => name === "backup_preferences"),
  ).toBe(false);
  const { retireDesktop } = await import("../ipc/desktop");
  retireDesktop();
  await Promise.resolve();
  vi.resetModules();
  mockIPC(mock, { shouldMockEvents: true });
  const { initializeDesktop } = await import("./desktopStartup");
  const result = await initializeDesktop();
  expect(result.fault).toBeUndefined();
  expect(localStorage.getItem(samplePrefix + "theme")).toBe("light");
  expect(localStorage.getItem("benzi.ui.theme")).toBeNull();
});

test.each(["空库", "窗口故障", "服务故障", "偏好确认失败"])(
  "%s 的实际启动入口不挂载业务、不轮询或更新，保留日志和关闭操作",
  async (scenario) => {
    const interval = vi.spyOn(window, "setInterval");
    const invoke = vi.fn((name: string) => {
      if (name === "window_bootstrap") {
        if (scenario === "空库") return empty;
        if (scenario === "窗口故障") return { ...empty, fault: failure };
        return sampleDesktop;
      }
      if (name === "app_info")
        return {
          services:
            scenario === "服务故障"
              ? { state: "failed", error: failure }
              : { state: "ready", error: null },
        };
      if (name === "backup_startup")
        return { failed: false, preferences: null };
      if (name === "backup_preferences") throw failure;
      if (name === "libraries_list")
        return {
          context:
            scenario === "窗口故障" || scenario === "空库"
              ? null
              : sampleLibrary,
          libraries: [],
        };
      return null;
    });
    localStorage.setItem("benzi.ui.closeAction", "exit");
    localStorage.setItem("benzi.ui.theme", "light");
    mockIPC(invoke, { shouldMockEvents: true });
    const native = spyWindowInvoke();
    await import("../main");
    await screen.findByText("尚未登记资料库。");
    if (scenario !== "空库") screen.getByRole("region", { name: "启动错误" });
    expect(screen.queryByRole("navigation", { name: "主导航" })).toBeNull();
    expect(screen.queryByText("检查更新")).toBeNull();
    expect(localStorage.getItem("benzi.ui.theme")).toBe("light");
    expect(localStorage.getItem(samplePrefix + "theme")).toBeNull();
    const calls = invoke.mock.calls.map(([name]) => name);
    const expected = ["window_bootstrap"];
    if (scenario !== "窗口故障" && scenario !== "空库")
      expected.push("app_info");
    if (scenario === "偏好确认失败")
      expected.push("backup_startup", "backup_preferences");
    expect(calls.slice(0, expected.length)).toEqual(expected);
    expect(calls[expected.length]).toBe("libraries_list");
    expect(
      calls.slice(expected.length).every((name) => name === "libraries_list"),
    ).toBe(true);
    expect(interval.mock.calls.some(([, delay]) => delay === 10000)).toBe(
      false,
    );
    fireEvent.click(screen.getByRole("button", { name: "打开日志文件夹" }));
    expect(invoke).toHaveBeenCalledWith("app_open_logs", {});
    const { emitMockEvent } = await import("../ipc/mockEvents");
    // DOM 首帧出现早于 React effect，按真正的事件订阅时刻触发一次原生请求。
    await vi.waitFor(() =>
      expect(native).toHaveBeenCalledWith(
        "plugin:event|listen",
        expect.objectContaining({ event: "app:close-requested" }),
        undefined,
      ),
    );
    await emitMockEvent("app:close-requested", null);
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("app_window_close", {
        args: { action: "exit" },
      }),
    );
  },
);

test("启动期间先监听并重读，只有本库服务就绪才能开始偏好同步", async () => {
  const invoke = vi.fn((name: string) => {
    if (name === "window_bootstrap") return sampleDesktop;
    if (name === "app_info")
      return { services: { state: "starting", error: null } };
    if (name === "backup_startup") return { preferences: null, failed: false };
    return null;
  });
  mockIPC(invoke, { shouldMockEvents: true });
  const { initializeDesktop } = await import("./desktopStartup");
  const task = initializeDesktop();
  await vi.waitFor(() =>
    expect(invoke.mock.calls.map(([name]) => name)).toEqual([
      "window_bootstrap",
      "app_info",
      "app_info",
    ]),
  );
  const { invoke: emit } = await import("@tauri-apps/api/core");
  const send = (selectionEpoch: string) =>
    emit("plugin:event|emit", {
      event: "app:services",
      payload: {
        context: { ...sampleLibrary, selectionEpoch },
        payload: { state: "ready", error: null },
      },
    });
  await send("3");
  expect(invoke.mock.calls).toHaveLength(3);
  await send("1");
  await expect(task).resolves.toMatchObject({
    info: { services: { state: "ready" } },
  });
  expect(invoke.mock.calls.map(([name]) => name)).toEqual([
    "window_bootstrap",
    "app_info",
    "app_info",
    "backup_startup",
    "backup_preferences",
  ]);
});

test("新库不继承旧库的主题、自动注音、阅读方向和筛选，跨端默认停服且不自动授权", async () => {
  const { createLibraryMock } = await import("../mocks/libraryMock");
  const mock = createLibraryMock(0);
  const invoke = vi.fn((name: string, payload?: Parameters<typeof mock>[1]) => {
    if (name === "window_bootstrap")
      return {
        ...sampleDesktop,
        legacy: false,
        theme: "light",
        updateUnavailable: "未验证更新配置",
      };
    return mock(name, payload);
  });
  mockIPC(invoke, { shouldMockEvents: true });
  localStorage.setItem("benzi.ui.theme", "dark");
  localStorage.setItem("benzi.ui.display.katakanaGloss", "true");
  localStorage.setItem("benzi.ui.libraryQuery", '{"text":"旧库筛选"}');
  localStorage.setItem("benzi.viewer.direction", "rtl");
  await import("../main");
  await screen.findByRole("navigation", { name: "主导航" });
  const { readUiPref, readLibraryQuery, writeUiPref, clearUiOverride } =
    await import("./uiPrefs");
  expect(readUiPref("theme")).toBe("light");
  expect(readUiPref("reader.direction")).toBe("ltr");
  expect(readUiPref("display.katakanaGloss")).toBe("false");
  expect(readLibraryQuery().text).toBeNull();
  expect(localStorage.getItem("benzi.ui.legacyOwner")).toBeNull();
  expect(localStorage.getItem("benzi.viewer.direction")).toBe("rtl");
  expect(document.documentElement.dataset.theme).toBe("light");
  writeUiPref("theme", "dark");
  expect(readUiPref("theme")).toBe("dark");
  clearUiOverride("theme");
  expect(readUiPref("theme")).toBe("light");
  fireEvent.click(screen.getByRole("button", { name: "设置" }));
  await screen.findByText("未验证更新配置");
  expect(screen.getByTitle("跨端访问")).toBeTruthy();
  await screen.findByText(/未分享任何资料库/);
  expect(screen.getByText("已停止")).toBeTruthy();
  expect(
    screen
      .getByRole("switch", { name: "启用跨端访问" })
      .getAttribute("aria-checked"),
  ).toBe("false");
  // 两入口可重复读取状态，禁止自动启用、授权、配对和触发更新。
  const calls = invoke.mock.calls
    .map(([name]) => name)
    .filter(
      (name) => name.startsWith("remote_") || name.startsWith("app_update_"),
    );
  expect(new Set(calls)).toEqual(
    new Set([
      "remote_status",
      "remote_sessions_list",
      "remote_permissions_get",
    ]),
  );
  const { importPreferences } = await import("../app/backupPreferences");
  expect(() =>
    importPreferences(
      { entries: [["benzi.ui.theme", "light"]] },
      sampleLibrary.libraryUid,
    ),
  ).toThrow();
  expect(() => importPreferences({ entries: [] }, "b".repeat(32))).toThrow();
});
