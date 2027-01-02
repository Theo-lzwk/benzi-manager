import { samplePrefix } from "./mocks/desktop";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { StrictMode } from "react";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { writeUiPref } from "./state/uiPrefs";
import appIcon from "./assets/app-icon.png";
import { App } from "./App";
import { trialVersion } from "./app/displayVersion";
import { reportFailure } from "./components/Feedback";
import {
  commands,
  EVENTS,
  onEvent,
  type ScanSummary,
  type AppInfo,
  type AddRootArgs,
  type FolderNodeDto,
  type FolderRuleArgs,
  type FoldersArgs,
  type IpcError,
  type JobsSummary,
  type RootDto,
  type WorkDetail,
} from "./ipc";
import { emitMockEvent } from "./ipc/mockEvents";
import { createLibraryMock } from "./mocks/libraryMock";

let lifetime: AbortController;

beforeEach(() => {
  lifetime = new AbortController();
});

test("普通区域屏蔽系统右键菜单，编辑框放行，卡片仍有程序菜单", async () => {
  mockIPC(createLibraryMock(3, lifetime.signal), { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const nav = screen.getByRole("navigation", { name: "主导航" });
  expect(fireEvent.contextMenu(nav)).toBe(false);
  expect(screen.queryByRole("menu")).toBeNull();
  const search = await screen.findByRole("combobox", { name: "搜索作品" });
  expect(fireEvent.contextMenu(search)).toBe(true);
  expect(screen.queryByRole("menu")).toBeNull();
  const title = await screen.findByText("サンプル作品 00001");
  expect(fireEvent.contextMenu(title, { clientX: 20, clientY: 20 })).toBe(
    false,
  );
  expect(screen.getByRole("menu")).toBeTruthy();
});

afterEach(() => {
  lifetime.abort();
  cleanup();
  vi.unstubAllGlobals();
  clearMocks();
  localStorage.clear();
});

test("跨组切换先绘制两帧再关闭材质，开启成功后一帧才透明，切换和卸载取消旧帧", async () => {
  const frames = new Map<number, FrameRequestCallback>();
  let id = 0;
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    frames.set(++id, callback);
    return id;
  });
  vi.stubGlobal("cancelAnimationFrame", (key: number) => frames.delete(key));
  function advance() {
    const pending = [...frames.values()];
    frames.clear();
    act(() => pending.forEach((callback) => callback(performance.now())));
  }
  const mock = createLibraryMock(0, lifetime.signal);
  const captions: unknown[] = [];
  let nativeApplied = true;
  mockIPC(
    (command, payload) => {
      if (command === "sync_caption" && payload && "backdrop" in payload) {
        captions.push(payload.backdrop);
        return (
          nativeApplied &&
          (payload.backdrop === "acrylic" || payload.backdrop === "mica")
        );
      }
      return mock(command, payload);
    },
    { shouldMockEvents: true },
  );
  const { unmount } = render(<App />);
  const { dataset } = document.documentElement;
  await act(async () => {});
  expect(dataset.nativeBackdrop).not.toBe("true");
  advance();
  expect(dataset.nativeBackdrop).toBe("true");
  act(() => writeUiPref("surfaceStyle", "gradient"));
  expect(dataset.surface).toBe("gradient");
  expect(dataset.nativeBackdrop).toBe("false");
  advance();
  expect(captions).toEqual(["acrylic"]);
  advance();
  expect(captions).toEqual(["acrylic", "gradient"]);
  await act(async () => writeUiPref("surfaceStyle", "mica"));
  expect(captions.at(-1)).toBe("mica");
  expect(dataset.nativeBackdrop).toBe("false");
  act(() => writeUiPref("surfaceStyle", "solid"));
  advance();
  expect(dataset.nativeBackdrop).toBe("false");
  await act(async () => writeUiPref("surfaceStyle", "acrylic"));
  advance();
  expect(dataset.nativeBackdrop).toBe("true");
  expect(captions).not.toContain("solid");
  nativeApplied = false;
  await act(async () => writeUiPref("surfaceStyle", "mica"));
  expect(dataset.nativeBackdrop).toBe("false");
  nativeApplied = true;
  await act(async () => writeUiPref("surfaceStyle", "acrylic"));
  expect(dataset.nativeBackdrop).toBe("false");
  advance();
  expect(dataset.nativeBackdrop).toBe("true");
  act(() => writeUiPref("surfaceStyle", "solid"));
  advance();
  unmount();
  advance();
  expect(captions).not.toContain("solid");
  expect(dataset.nativeBackdrop).toBeUndefined();
});

test("外观随材质与主题同步，过期回复和卸载不留下透视状态", async () => {
  const mock = createLibraryMock(0, lifetime.signal);
  vi.stubGlobal("requestAnimationFrame", undefined);
  let resolveBackdrop!: (value: boolean) => void;
  const caption = vi.fn();
  mockIPC(
    (command, payload) => {
      if (command === "sync_caption") {
        caption(payload);
        if (payload && "backdrop" in payload && payload.backdrop === "mica")
          return new Promise<boolean>((resolve) => {
            resolveBackdrop = resolve;
          });
      }
      return mock(command, payload);
    },
    { shouldMockEvents: true },
  );
  const { unmount } = render(<App />);
  const { dataset } = document.documentElement;
  await waitFor(() => expect(dataset.nativeBackdrop).toBe("true"));
  expect(dataset.surface).toBe("acrylic");
  expect(caption).toHaveBeenCalledWith({
    dark: true,
    backdrop: "acrylic",
    sharpCorners: false,
  });
  act(() => writeUiPref("sharpCorners", "true"));
  expect(dataset.sharpCorners).toBe("true");
  expect(caption).toHaveBeenLastCalledWith({
    dark: true,
    backdrop: "acrylic",
    sharpCorners: true,
  });
  act(() => writeUiPref("sharpCorners", "false"));
  act(() => writeUiPref("theme", "light"));
  expect(caption).toHaveBeenLastCalledWith({
    dark: false,
    backdrop: "acrylic",
    sharpCorners: false,
  });
  act(() => writeUiPref("surfaceStyle", "mica"));
  expect(dataset.surface).toBe("mica");
  expect(dataset.nativeBackdrop).toBe("true");
  expect(caption).toHaveBeenLastCalledWith({
    dark: false,
    backdrop: "mica",
    sharpCorners: false,
  });
  await act(async () => writeUiPref("surfaceStyle", "solid"));
  expect(dataset.nativeBackdrop).toBe("false");
  expect(caption).toHaveBeenLastCalledWith({
    dark: false,
    backdrop: "solid",
    sharpCorners: false,
  });
  await act(async () => {
    resolveBackdrop(true);
  });
  expect(dataset.surface).toBe("solid");
  expect(dataset.nativeBackdrop).toBe("false");
  act(() => writeUiPref("surfaceStyle", "mica"));
  expect(caption).toHaveBeenLastCalledWith({
    dark: false,
    backdrop: "mica",
    sharpCorners: false,
  });
  unmount();
  await act(async () => {
    resolveBackdrop(true);
  });
  expect(dataset.surface).toBeUndefined();
  expect(dataset.sharpCorners).toBeUndefined();
  expect(dataset.nativeBackdrop).toBeUndefined();
});

test("显示版本、数据与日志目录，深浅主题可切换", async () => {
  const mock = createLibraryMock(0, lifetime.signal);
  const openLogs = vi.fn(() => null);
  const heading = "本子管理器 v" + (trialVersion || "9.9.9-test");
  const info: AppInfo = {
    version: "9.9.9-test",
    dataDir: String.raw`\\?\X:\示例数据`,
    library: null,
    libraryReadable: false,
    schemaVersion: 1,
    services: { state: "ready", error: null },
  };
  mockIPC(
    (command, payload) =>
      command === "app_info"
        ? info
        : command === "app_open_logs"
          ? openLogs()
          : mock(command, payload),
    { shouldMockEvents: true },
  );
  const { unmount } = render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  expect(await screen.findByRole("heading", { name: heading })).toBeTruthy();
  expect(
    await screen.findByRole("heading", { name: "添加你的第一个资料库文件夹" }),
  ).toBeTruthy();
  const settings = screen.getByRole("button", { name: "设置" });
  expect(settings.title).toBe("设置");
  expect(settings.textContent).toBe("");
  expect(
    within(screen.getByRole("navigation", { name: "主导航" })).queryByRole(
      "button",
      { name: "设置" },
    ),
  ).toBeNull();
  expect(settings.getAttribute("aria-current")).toBeNull();
  fireEvent.click(settings);
  expect(settings.getAttribute("aria-current")).toBe("page");
  expect(screen.getByText(String.raw`X:\示例数据`)).toBeTruthy();
  expect(await screen.findByText(String.raw`X:\示例数据\logs`)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "打开日志文件夹" }));
  expect(openLogs).toHaveBeenCalledOnce();
  expect(await screen.findByText("扫描线程数")).toBeTruthy();

  expect(
    within(screen.getByRole("banner")).queryByRole("button", {
      name: /切换到/,
    }),
  ).toBeNull();
  const theme = screen.getByRole("button", { name: "切换到浅色" });
  expect(theme.title).toBe("切换到浅色");
  expect(theme.textContent).toBe("");
  fireEvent.click(theme);
  expect(document.documentElement.dataset.theme).toBe("light");
  expect(localStorage.getItem(samplePrefix + "theme")).toBe("light");
  unmount();
  render(<App />);
  expect(document.documentElement.dataset.theme).toBe("light");
  fireEvent.click(screen.getByRole("button", { name: "切换到深色" }));
  expect(document.documentElement.dataset.theme).toBe("dark");
  expect(localStorage.getItem(samplePrefix + "theme")).toBe("dark");
  await screen.findByRole("heading", { name: heading });
});

test("根目录区分磁盘未连接、根目录找不到和目录内的失效版本", async () => {
  const mock = createLibraryMock(2, lifetime.signal);
  const root: RootDto = {
    id: 1,
    volumeId: 1,
    displayName: "示例目录",
    path: null,
    lastKnownPath: "X:/示例目录",
    online: false,
    enabled: true,
    editionCount: 2,
    missingCount: 0,
    lastFullScanAt: null,
    lastCheckAt: null,
    scanning: false,
  };
  mockIPC(
    (command, payload) =>
      command === "roots_list"
        ? ([
            {
              ...root,
              displayName: "示例磁盘",
              offlineReason: "volume_offline",
            },
            {
              ...root,
              id: 2,
              displayName: "示例根目录",
              offlineReason: "root_missing",
            },
            {
              ...root,
              id: 3,
              displayName: "示例失效版本",
              online: true,
              missingCount: 1,
              offlineReason: null,
            },
            { ...root, id: 4, displayName: "示例旧记录" },
          ] satisfies RootDto[])
        : mock(command, payload),
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "文件夹" }));
  fireEvent.click(screen.getByRole("button", { name: "根目录" }));
  for (const [name, reason] of [
    ["示例磁盘", "磁盘未连接"],
    ["示例根目录", "找不到根目录"],
    ["示例失效版本", "文件已不在原位置"],
    ["示例旧记录", "离线"],
  ]) {
    const heading = await screen.findByRole("heading", { name });
    expect(heading.closest("article")?.textContent).toContain(reason);
  }
});

test("占位命令显示功能未实现，app_info 的数据库错误有顶部横幅和可展开详情", async () => {
  const database = {
    code: "database",
    message: "无法打开数据库",
    detail: "示例诊断",
    retryable: false,
  } satisfies IpcError;
  const stub = {
    code: "not_implemented",
    message: "命令尚未接线",
    detail: null,
    retryable: false,
  } satisfies IpcError;
  mockIPC(
    (command) => {
      throw command === "app_info" ? database : stub;
    },
    { shouldMockEvents: true },
  );
  const { container } = render(<App />);
  expect(
    await screen.findByRole("heading", { name: "此功能尚未实现" }),
  ).toBeTruthy();
  await waitFor(() =>
    expect(container.querySelector(".database-banner")?.textContent).toBe(
      database.message,
    ),
  );
  const toast = screen
    .getAllByRole("alert")
    .find(
      (element) =>
        element.closest(".toast") && element.textContent === database.message,
    );
  const details = toast?.closest(".toast")?.querySelector("details");
  expect(details?.textContent).toContain(database.detail);
  fireEvent.click(screen.getByRole("button", { name: "文件夹" }));
  fireEvent.click(screen.getByRole("button", { name: "根目录" }));
  expect(await screen.findByRole("heading", { name: "根目录" })).toBeTruthy();
});

test("注册晚于卸载完成时解除订阅，解除失败通过 Toast 报告", async () => {
  const mock = createLibraryMock(0, lifetime.signal);
  const registrations: ((id: number) => void)[] = [];
  const releases: number[] = [];
  mockIPC((name, payload) => {
    if (name === "plugin:event|emit") return null;
    if (name === "plugin:event|listen")
      return new Promise<number>((resolve) => registrations.push(resolve));
    if (name === "plugin:event|unlisten") {
      releases.push((payload as { eventId: number }).eventId);
      throw {
        code: "io",
        message: "解除示例订阅失败",
        detail: null,
        retryable: true,
      } satisfies IpcError;
    }
    return mock(name, payload);
  });
  const app = render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
  const half = registrations.length / 2;
  expect(half).toBeGreaterThan(0);
  await act(async () => registrations.forEach((resolve, id) => resolve(id)));
  expect(await screen.findByText("解除示例订阅失败")).toBeTruthy();
  expect(releases).toEqual(Array.from({ length: half }, (_, id) => id));
  app.unmount();
  await act(async () => {
    // app_info 返回后才发起后台服务订阅，它仍可能在卸载时等待注册。
    registrations.slice(2 * half).forEach((resolve, offset) => {
      resolve(2 * half + offset);
    });
  });
  await waitFor(() => expect(releases).toHaveLength(registrations.length));
});

test("根目录浏览、添加失败与成功、删除确认和卷变更刷新离线标记", async () => {
  const mock = createLibraryMock(20, lifetime.signal);
  let added: RootDto | undefined;
  let online = false;
  const invoke = vi.fn((name: string, payload?: Parameters<typeof mock>[1]) => {
    if (name === "roots_list") {
      const initial = mock(name, payload) as RootDto[];
      const roots = initial.map((root) =>
        root.id !== 2 || !online
          ? root
          : { ...root, online, path: root.lastKnownPath },
      );
      return added ? [...roots, added] : roots;
    }
    if (name === "roots_add") {
      const { path } = (payload as { args: AddRootArgs }).args;
      if (path === "X:/示例资料库") {
        throw {
          code: "already_exists",
          message: "该根目录已存在",
          detail: null,
          retryable: false,
        } satisfies IpcError;
      }
      added = {
        id: 3,
        volumeId: 3,
        displayName: "示例新增目录",
        path: "\\\\?\\Z:\\示例新增目录",
        lastKnownPath: "\\\\?\\Z:\\示例新增目录",
        online: true,
        enabled: true,
        editionCount: 0,
        missingCount: 0,
        lastFullScanAt: null,
        lastCheckAt: null,
        scanning: true,
      };
      return added;
    }
    if (name === "roots_remove") {
      added = undefined;
      return null;
    }
    return mock(name, payload);
  });
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "文件夹" }));
  fireEvent.click(screen.getByRole("button", { name: "根目录" }));
  const offline = (
    await screen.findByRole("heading", { name: "示例归档" })
  ).closest("article")!;
  expect(within(offline).getByText("磁盘未连接")).toBeTruthy();
  expect(screen.getByRole("region", { name: "后台状态" }).textContent).toMatch(
    /离线 [1-9]/,
  );
  expect(within(offline).getByText("Y:/示例归档")).toBeTruthy();

  const path = screen.getByRole("textbox", { name: "添加资料库文件夹" });
  fireEvent.change(path, { target: { value: "X:/示例资料库" } });
  fireEvent.click(screen.getByRole("button", { name: "添加" }));
  expect(await screen.findByRole("alert", { name: "" })).toHaveProperty(
    "textContent",
    "该根目录已存在",
  );

  fireEvent.click(screen.getByRole("button", { name: "浏览…" }));
  // S003 §7.1.5：选好文件夹后直接添加，不用再点「添加」
  const article = (
    await screen.findByRole("heading", { name: "示例新增目录" })
  ).closest("article")!;
  expect(invoke).toHaveBeenCalledWith("plugin:dialog|open", {
    options: { directory: true, multiple: false },
  });
  expect(path).toHaveProperty("value", "");

  expect(screen.getByText(/已添加「示例新增目录」，正在扫描/)).toBeTruthy();
  expect(within(article).getByText("Z:\\示例新增目录")).toBeTruthy();
  expect(within(article).getByText("正在扫描")).toBeTruthy();
  for (const name of ["全量扫描", "增量检查", "校验"]) {
    const action = within(article).getByRole("button", { name });
    expect(action).toHaveProperty("disabled", true);
    expect(action.title).toBe("正在扫描");
  }
  fireEvent.click(screen.getByRole("button", { name: "关闭添加提示" }));
  expect(screen.queryByText(/已添加「示例新增目录」/)).toBeNull();
  fireEvent.click(within(article).getByRole("button", { name: "删除" }));
  let dialog = screen.getByRole("dialog", {
    name: "删除根目录「示例新增目录」",
  });
  expect(
    within(dialog).getByText(
      "只删除本程序里的记录，不会删除硬盘上的文件。Z:\\示例新增目录",
    ),
  ).toBeTruthy();
  fireEvent.click(within(dialog).getByRole("button", { name: "取消" }));
  expect(
    invoke.mock.calls.filter(([name]) => name === "roots_remove"),
  ).toHaveLength(0);
  fireEvent.click(within(article).getByRole("button", { name: "删除" }));
  dialog = screen.getByRole("dialog");
  fireEvent.click(within(dialog).getByRole("button", { name: "删除记录" }));
  await waitFor(() =>
    expect(screen.queryByRole("heading", { name: "示例新增目录" })).toBeNull(),
  );
  expect(invoke).toHaveBeenCalledWith("roots_remove", { args: { rootId: 3 } });

  online = true;
  await act(() =>
    emitMockEvent(EVENTS.volumeChanged, {
      id: 2,
      serialHex: "00000002",
      label: null,
      mountPath: "Y:/",
      online,
      busType: "virtual",
      seekPenalty: null,
    }),
  );
  await waitFor(() => expect(within(offline).getByText("在线")).toBeTruthy());
});

test("可提交扩展长度的 Unicode 路径，模拟根目录拒绝与数据目录重叠", async () => {
  const mock = createLibraryMock(0, lifetime.signal);
  const invoke = vi.fn(mock);
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "文件夹" }));
  fireEvent.click(screen.getByRole("button", { name: "根目录" }));
  const input = screen.getByRole("textbox", { name: "添加资料库文件夹" });
  const add = screen.getByRole("button", { name: "添加" });
  const path = "\\\\?\\X:\\" + "样本あＡ\\".repeat(55) + "示例末段 ";
  fireEvent.change(input, { target: { value: path } });
  fireEvent.click(add);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("roots_add", { args: { path } }),
  );
  await screen.findByRole("heading", { name: "示例末段" });

  const dataDir = (await commands.appInfo()).dataDir;
  fireEvent.change(input, { target: { value: dataDir + "/示例子目录" } });
  fireEvent.click(add);
  await screen.findByText("该路径与数据目录重叠");
  expect(screen.queryByRole("heading", { name: "示例子目录" })).toBeNull();
});

test("模拟扫描中删除根目录会取消任务，定时器到期也不会再次报告成功", async () => {
  mockIPC(createLibraryMock(2, lifetime.signal), { shouldMockEvents: true });
  vi.useFakeTimers();
  const finished: ScanSummary[] = [];
  const stop = await onEvent(EVENTS.scanFinished, (event) =>
    finished.push(event),
  );
  try {
    const jobId = await commands.rootsRescan({ rootId: 1, mode: "verify" });
    await commands.rootsRemove({ rootId: 1 });
    expect((await commands.jobsSummary()).running).toBe(0);
    await vi.advanceTimersByTimeAsync(1000);
    expect(finished).toHaveLength(1);
    expect(finished[0]).toMatchObject({
      jobId,
      rootId: 1,
      mode: "verify",
      status: "cancelled",
    });
  } finally {
    await stop();
    vi.useRealTimers();
  }
});

test("详情标签自动补全与回车添加，删除自动标签先确认，写入失败回滚", async () => {
  const mock = createLibraryMock(10, lifetime.signal);
  let rejectRemoval: (error: IpcError) => void = () => undefined;
  const failure = new Promise<never>((_resolve, reject) => {
    rejectRemoval = reject;
  });
  const invoke = vi.fn((name: string, payload?: Parameters<typeof mock>[1]) =>
    name === "work_remove_tag" ? failure : mock(name, payload),
  );
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  const drawer = await screen.findByRole("region", { name: "作品详情" });
  const input = await within(drawer).findByRole("combobox", {
    name: "Tag 名称",
  });
  fireEvent.change(input, { target: { value: "待" } });
  expect(
    await within(drawer).findByRole("option", { name: /待读 · 个人/u }),
  ).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith("tags_candidates", {
    args: { namespace: null, query: "待", cursor: null, limit: 40 },
  });
  fireEvent.keyDown(input, { key: "ArrowDown" });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(
    await within(drawer).findByRole("button", { name: "删除 Tag 待读" }),
  ).toBeTruthy();
  await waitFor(() => expect(input).toHaveProperty("value", ""));
  expect(invoke).toHaveBeenCalledWith("work_add_existing_tag", {
    args: {
      workId: 1,
      selection: {
        tagId: expect.any(Number),
        namespace: "personal",
        name: "待读",
        token: expect.stringMatching(/.+/u),
      },
    },
  });

  fireEvent.click(
    within(drawer).getByRole("button", { name: "删除 Tag 示例作者" }),
  );
  const dialog = screen.getByRole("dialog", { name: "删除 Tag「示例作者」" });
  expect(
    within(dialog).getByText("删除后，以后不会再自动加回此 Tag。"),
  ).toBeTruthy();
  expect(
    invoke.mock.calls.filter(([name]) => name === "work_remove_tag"),
  ).toHaveLength(0);
  fireEvent.click(within(dialog).getByRole("button", { name: "删除 Tag" }));
  expect(
    within(drawer).queryByRole("button", { name: "删除 Tag 示例作者" }),
  ).toBeNull();
  await act(async () => {
    rejectRemoval({
      code: "database",
      message: "标签写入失败",
      detail: "示例详情",
      retryable: false,
    });
  });
  expect(
    await within(drawer).findByRole("button", { name: "删除 Tag 示例作者" }),
  ).toBeTruthy();
  expect(screen.getByRole("alert").textContent).toBe("标签写入失败");
  const detail = mock("work_get", { args: { workId: 1 } }) as WorkDetail;
  expect(detail.tags.some((tag) => tag.tag.name === "待读")).toBe(true);
});

test("两部作品关后同文失败，原号重试成功只移除本次失败提示", async () => {
  const mock = createLibraryMock(3, lifetime.signal);
  const timeout = {
    code: "timeout",
    retryable: true,
    message: "写入超时",
    detail: null,
  };
  let fail!: () => void;
  const requests: unknown[] = [];
  mockIPC(
    (name, payload) => {
      if (name === "reading_tags_submit") {
        requests.push(structuredClone(payload));
        if (requests.length <= 2)
          return new Promise<never>((_, reject) => {
            fail = () => reject(timeout);
          });
        if (requests.length === 3) throw timeout;
      }
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  const status = await commands.localImportStatus();
  await commands.localImportSave({
    libraryUid: status.libraryUid,
    enabled: true,
    onScan: false,
    rules: { ...status.rules, content: "pending" },
    confirmAuto: false,
  });
  render(<App />);
  const click = (name: string) =>
    fireEvent.click(screen.getByRole("button", { name }));
  const open = async (id: number) =>
    fireEvent.click(await screen.findByText("サンプル作品 0000" + id));
  const failures = () => screen.queryAllByText(/标签未能保存/u);
  click("资料库");
  for (const id of [1, 2]) {
    await open(id);
    const toggle = await screen.findByRole("button", { name: /作品自带标签/u });
    if (toggle.getAttribute("aria-expanded") === "false")
      fireEvent.click(toggle);
    click("添加 旅行");
    click("关闭摘要");
    await act(async () => fail());
    expect(failures()).toHaveLength(id);
  }
  await open(2);
  fireEvent.click(await screen.findByRole("button", { name: "重试保存" }));
  await screen.findByText("写入超时");
  expect(failures()).toHaveLength(2);
  click("重试保存");
  await screen.findByText("已添加到本作");
  expect(failures()).toHaveLength(1);
  click("关闭摘要");
  expect(failures()).toHaveLength(1);
  // 第二部作品成功后，模拟库的共享修订已改变，第一部仍需核对。
  await open(1);
  await screen.findByText(/请重新读取后再选择/u);
  expect(screen.queryByText("重试保存")).toBeNull();
  expect(failures()).toHaveLength(1);
  expect(requests).toEqual([
    requests[0],
    requests[1],
    requests[1],
    requests[1],
  ]);
  expect(requests[0]).toMatchObject({
    args: { workId: 1, operationId: expect.any(String) },
  });
  expect(requests[1]).toMatchObject({
    args: { workId: 2, operationId: expect.any(String) },
  });
});

test.each(["封面墙", "文字列表"])(
  "%s 进入详情再返回恢复原视图和滚动位置",
  async (view) => {
    mockIPC(createLibraryMock(100, lifetime.signal), {
      shouldMockEvents: true,
    });
    const { container } = render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "资料库" }));
    if (view === "文字列表")
      fireEvent.click(await screen.findByRole("button", { name: view }));
    const title = await screen.findByText("サンプル作品 00001");
    const scroll = () =>
      container.querySelector<HTMLElement>(".virtual-scroll")!;
    scroll().scrollTop = 321;
    fireEvent.scroll(scroll());
    fireEvent.click(title);
    fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
    const page = within(
      await screen.findByRole("region", { name: "作品详情" }),
    );
    if (view === "封面墙")
      fireEvent.click(page.getByRole("button", { name: "返回" }));
    else fireEvent.mouseDown(window, { button: 3 });
    await waitFor(() => expect(scroll()?.scrollTop).toBe(321));
    expect(
      view === "封面墙"
        ? screen.getByRole("listbox", { name: view })
        : screen.getByRole("grid", { name: "作品列表" }),
    ).toBeTruthy();
  },
);

test("详情可打开查看器且 Esc 返回详情，离线及缺失版本禁用打开和资源管理器入口", async () => {
  const invoke = vi.fn(createLibraryMock(19, lifetime.signal));
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  const drawer = await screen.findByRole("region", { name: "作品详情" });
  fireEvent.click(await within(drawer).findByRole("button", { name: "打开" }));
  const viewer = await screen.findByRole("dialog", { name: "查看器" });
  const slider = await within(viewer).findByRole<HTMLInputElement>("slider");
  expect(slider.value).toBe("1");
  await act(async () =>
    fireEvent.keyDown(within(viewer).getByRole("button", { name: "关闭" }), {
      key: "Escape",
    }),
  );
  expect(Boolean(screen.queryByRole("dialog", { name: "查看器" }))).toBe(false);
  for (const id of ["00013", "00019"]) {
    fireEvent.click(screen.getByRole("button", { name: "返回" }));
    const grid = within(await screen.findByRole("listbox", { name: "封面墙" }));
    fireEvent.click(await grid.findByText(`サンプル作品 ${id}`));
    fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
    const detail = within(
      await screen.findByRole("region", { name: "作品详情" }),
    );
    const open = await detail.findByRole<HTMLButtonElement>("button", {
      name: "打开",
    });
    if (id === "00013") {
      expect(detail.getByText("请接上硬盘")).toBeTruthy();
      expect(detail.getByRole("img")).toBeTruthy();
    }
    expect(open.disabled).toBe(true);
    fireEvent.click(detail.getByRole("button", { name: "更多" }));
    const reveal = screen.getByRole("menuitem", { name: "在资源管理器中显示" });
    expect(reveal.getAttribute("aria-disabled")).toBe("true");
    fireEvent.keyDown(reveal, { key: "Enter" });
    fireEvent.keyDown(reveal, { key: "Escape" });
  }
  expect(invoke.mock.calls.map(([name]) => name)).not.toContain(
    "edition_reveal",
  );
});

test.each(["starting", "failed", "ready"] as const)(
  "先读取后台服务状态 %s，订阅事件后更新提示",
  async (state) => {
    const mock = createLibraryMock(0, lifetime.signal);
    const error: IpcError = {
      code: "io",
      message: "示例服务无法启动",
      detail: null,
      retryable: true,
    };
    let respond: (info: AppInfo) => void = () => undefined;
    const info = mock("app_info") as AppInfo;
    const initial = new Promise<AppInfo>((resolve) => {
      respond = resolve;
    });
    mockIPC(
      (name, payload) => (name === "app_info" ? initial : mock(name, payload)),
      {
        shouldMockEvents: true,
      },
    );
    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "资料库" }));
    const statusRegion = within(
      screen.getByRole("region", { name: "后台状态" }),
    );
    await act(() =>
      emitMockEvent(EVENTS.appServices, { state: "failed", error }),
    );
    expect(statusRegion.queryByText(/后台服务启动失败/)).toBeNull();
    await act(async () =>
      respond({
        ...info,
        services: { state, error: state === "failed" ? error : null },
      }),
    );

    expect(!!statusRegion.queryByText("正在启动…")).toBe(state === "starting");
    expect(!!statusRegion.queryByText("后台服务启动失败")).toBe(
      state === "failed",
    );
    await act(() =>
      emitMockEvent(EVENTS.appServices, { state: "failed", error }),
    );
    const summary = statusRegion.getByText("后台服务启动失败");
    expect(statusRegion.queryByRole("dialog")).toBeNull();
    fireEvent.click(summary);
    const details = statusRegion.getByRole("dialog", { name: "后台状态详情" });
    expect(details.textContent).toContain(error.message);
    expect(details.querySelector("code")?.textContent).toBe("io");
    fireEvent.pointerDown(document.body, { button: 3 });
    expect(statusRegion.getByRole("dialog")).toBe(details);
    fireEvent.mouseDown(document.body, { button: 3 });
    expect(statusRegion.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(summary.closest("button"));
    await act(() =>
      emitMockEvent(EVENTS.appServices, { state: "ready", error: null }),
    );
    expect(statusRegion.queryByText(/后台服务启动失败|正在启动/)).toBeNull();
  },
);

test("reset 后作品消失时移除旧详情和打开按钮", async () => {
  const mock = createLibraryMock(3, lifetime.signal);
  let removed = false;
  mockIPC(
    (name, payload) => {
      if (removed && name === "work_get")
        throw {
          code: "not_found",
          message: "示例作品已删除",
          detail: null,
          retryable: false,
        } satisfies IpcError;
      if (removed && name === "library_query") return { ids: [], total: 0 };
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  const drawer = screen.getByRole("region", { name: "作品详情" });
  await within(drawer).findByRole("button", { name: "打开" });
  removed = true;
  await act(() =>
    emitMockEvent(EVENTS.libraryChanged, {
      added: [],
      updated: [],
      removed: [],
      reset: true,
    }),
  );
  await screen.findByRole("alert");
  expect(within(drawer).queryByRole("button", { name: "打开" })).toBeNull();
  expect(within(drawer).queryByRole("group", { name: "评分" })).toBeNull();
});

test("评分写入失败时乐观值回滚，并恢复文件夹来源", async () => {
  const mock = createLibraryMock(4, lifetime.signal);
  let rejectRating: (error: IpcError) => void = () => undefined;
  const failure = new Promise<never>((_resolve, reject) => {
    rejectRating = reject;
  });
  const invoke = vi.fn((name: string, payload?: Parameters<typeof mock>[1]) =>
    name === "work_set_rating" ? failure : mock(name, payload),
  );
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  const drawer = screen.getByRole("region", { name: "作品详情" });
  await within(drawer).findByText("来自文件夹");
  fireEvent.click(within(drawer).getByRole("button", { name: "4 颗心" }));
  expect(invoke).toHaveBeenCalledWith("work_set_rating", {
    args: { workId: 1, rating: 8 },
  });
  expect(within(drawer).getByLabelText("当前评分").textContent).toBe("8 / 10");
  expect(within(drawer).queryByText("来自文件夹")).toBeNull();
  await act(async () => {
    rejectRating({
      code: "database",
      message: "评分写入失败",
      detail: null,
      retryable: false,
    });
  });
  expect(within(drawer).getByLabelText("当前评分").textContent).toBe("5 / 10");
  expect(within(drawer).getByText("来自文件夹")).toBeTruthy();
  expect(screen.getByRole("alert").textContent).toBe("评分写入失败");
});

test("扫描与任务事件更新顶栏，扫描结束后清除扫描状态", async () => {
  const mock = createLibraryMock(10, lifetime.signal);
  // 扫描状态由下方事件驱动，避免封面墙异步提交视口时插入模拟的空闲摘要。
  mockIPC(
    (name, payload) =>
      name === "covers_set_viewport" ? null : mock(name, payload),
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByRole("listbox", { name: "封面墙" });
  const statusRegion = screen.getByRole("region", { name: "后台状态" });
  expect(statusRegion.closest(".sidebar-actions")).toBeTruthy();
  expect(document.querySelector("footer")).toBeNull();
  await act(async () => {
    await emitMockEvent(EVENTS.scanProgress, {
      jobId: 5,
      rootId: 1,
      mode: "full",
      phase: "ingesting",
      dirsDone: 1,
      dirsTotal: 4,
      editionsFound: 6,
    });
    await emitMockEvent(EVENTS.jobsSummary, {
      queued: [0, 8, 3, 2],
      running: 1,
      failed: 0,
      paused: false,
      applyingFolderRules: true,
      phases: [
        { phase: "scan", queued: 0, running: 1, done: 0, failed: 0 },
        { phase: "cover", queued: 3, running: 1, done: 2, failed: 1 },
        { phase: "fingerprint", queued: 2, running: 1, done: 3, failed: 0 },
        { phase: "verify", queued: 1, running: 0, done: 0, failed: 0 },
        { phase: "folder_rules", queued: 0, running: 1, done: 1, failed: 0 },
        { phase: "thumbs_gc", queued: 1, running: 0, done: 0, failed: 0 },
      ],
    });
  });
  expect(
    within(statusRegion).getByRole("progressbar", { name: "扫描 1 / 4" }),
  ).toHaveProperty("value", 1);
  expect(statusRegion.querySelector(".status-dots")).toBeTruthy();
  for (const label of [
    "封面 2 / 7 · 失败 1",
    "指纹 3 / 6",
    "校验 0 / 1",
    "应用规则 1 / 2",
  ])
    expect(statusRegion.title).toContain(label);
  expect(within(statusRegion).getAllByRole("progressbar")).toHaveLength(1);

  await act(() =>
    emitMockEvent(EVENTS.scanProgress, {
      jobId: 5,
      rootId: 1,
      mode: "full",
      phase: "listing",
      dirsDone: 0,
      dirsTotal: null,
      editionsFound: 9,
    }),
  );
  const progress = within(statusRegion).getByRole("progressbar", {
    name: "扫描：已发现 9 本",
  });
  expect(progress.getAttribute("value")).toBeNull();
  await act(() =>
    emitMockEvent(EVENTS.scanFinished, {
      jobId: 5,
      rootId: 1,
      mode: "full",
      status: "ok",
      durationMs: 840,
      added: 2,
      updated: 0,
      missing: 0,
      relinked: 0,
      issues: 0,
    }),
  );
  const idle: JobsSummary = {
    queued: [0, 0, 0, 0],
    running: 0,
    failed: 0,
    paused: false,
    applyingFolderRules: false,
    phases: [],
  };
  await act(() => emitMockEvent(EVENTS.jobsSummary, idle));
  expect(statusRegion.dataset.state).toBe("idle");
  expect(statusRegion.textContent).not.toMatch(/后台空闲|在线根目录/);
  expect(statusRegion.title).toContain("后台空闲 · 在线根目录");
  expect(within(statusRegion).queryByRole("progressbar")).toBeNull();
  await act(() => emitMockEvent(EVENTS.jobsSummary, { ...idle, paused: true }));
  expect(within(statusRegion).getByText("已暂停")).toBeTruthy();
});

test.each(["roots_list", "jobs_summary"])(
  "启动时 %s 后到，空闲摘要只重读一次陈旧根目录",
  async (delayed) => {
    const mock = createLibraryMock(1, lifetime.signal);
    let release!: () => void;
    const pending = new Promise<void>((resolve) => {
      release = resolve;
    });
    let reads = 0;
    let scanning = true;
    mockIPC(
      async (name, payload) => {
        if (name === delayed) await pending;
        if (name === "roots_list") {
          reads++;
          return (mock(name, payload) as RootDto[]).map((root) => ({
            ...root,
            scanning,
          }));
        }
        if (name === "covers_set_viewport") return null;
        return mock(name, payload);
      },
      { shouldMockEvents: true },
    );
    await act(async () => {
      render(<App />);
    });
    const status = screen.getByRole("region", { name: "后台状态" });
    if (delayed === "jobs_summary") {
      expect(status.title).toContain("扫描：已发现 0 本");
      await act(() =>
        emitMockEvent(EVENTS.scanProgress, {
          jobId: 5,
          rootId: 1,
          mode: "full",
          phase: "listing",
          dirsDone: 0,
          dirsTotal: null,
          editionsFound: 3,
        }),
      );
      expect(status.title).toContain("扫描：已发现 3 本");
    } else expect(status.dataset.state).toBe("idle");
    await act(async () => {
      release();
    });
    expect(reads).toBe(2);
    expect(status.dataset.state).toBe("idle");
    await act(() =>
      emitMockEvent(EVENTS.jobsSummary, {
        ...(mock("jobs_summary") as JobsSummary),
        running: 1,
        phases: [{ phase: "cover", queued: 0, running: 1, done: 0, failed: 0 }],
      }),
    );
    expect(reads).toBe(2);
    expect(status.title).not.toContain("扫描：已发现 0 本");
    const progress = () =>
      emitMockEvent(EVENTS.scanProgress, {
        jobId: 6,
        rootId: 1,
        mode: "full",
        phase: "listing",
        dirsDone: 0,
        dirsTotal: null,
        editionsFound: 4,
      });
    const finish = () => {
      scanning = false;
      return emitMockEvent(
        EVENTS.jobsSummary,
        mock("jobs_summary") as JobsSummary,
      );
    };
    if (delayed === "roots_list") {
      await act(async () => {
        await progress();
        await finish();
      });
    } else {
      await act(progress);
      expect(status.title).toContain("扫描：已发现 4 本");
      await act(finish);
    }
    expect(reads).toBe(3);
    expect(status.dataset.state).toBe("idle");
  },
);

test("扫描从排队转入运行时刷新根目录扫描标志", async () => {
  const mock = createLibraryMock(1, lifetime.signal);
  const idle = mock("jobs_summary") as JobsSummary;
  let scanning = false;
  mockIPC(
    (name, payload) => {
      if (name === "roots_list")
        return (mock(name, payload) as RootDto[]).map((root) => ({
          ...root,
          scanning: root.id === 1 && scanning,
        }));
      if (name === "covers_set_viewport") return null;
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "文件夹" }));
  fireEvent.click(screen.getByRole("button", { name: "根目录" }));
  const article = (
    await screen.findByRole("heading", { name: "示例资料库" })
  ).closest("article")!;
  const button = within(article).getByRole("button", { name: "全量扫描" });
  await act(() =>
    emitMockEvent(EVENTS.jobsSummary, {
      ...idle,
      queued: [1, 0, 0, 0],
      phases: [{ phase: "scan", queued: 1, running: 0, done: 0, failed: 0 }],
    }),
  );
  expect(button).toHaveProperty("disabled", false);
  scanning = true;
  await act(() =>
    emitMockEvent(EVENTS.jobsSummary, {
      ...idle,
      running: 1,
      phases: [{ phase: "scan", queued: 0, running: 1, done: 0, failed: 0 }],
    }),
  );
  await waitFor(() => expect(button).toHaveProperty("disabled", true));
});

test("漏收扫描结束事件时排队校验保留进度，空闲摘要清除进度并刷新根目录", async () => {
  const mock = createLibraryMock(1, lifetime.signal);
  const idle = mock("jobs_summary") as JobsSummary;
  let scanning = true;
  mockIPC(
    (name, payload) => {
      if (name === "roots_list")
        return (mock(name, payload) as RootDto[]).map((root) => ({
          ...root,
          scanning: root.id === 1 && scanning,
        }));
      if (name === "covers_set_viewport") return null;
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "文件夹" }));
  fireEvent.click(screen.getByRole("button", { name: "根目录" }));
  const article = (
    await screen.findByRole("heading", { name: "示例资料库" })
  ).closest("article")!;
  const button = within(article).getByRole("button", { name: "全量扫描" });
  const status = screen.getByRole("region", { name: "后台状态" });
  await act(() =>
    emitMockEvent(EVENTS.scanProgress, {
      jobId: 5,
      rootId: 1,
      mode: "full",
      phase: "listing",
      dirsDone: 0,
      dirsTotal: null,
      editionsFound: 7,
    }),
  );
  await act(() =>
    emitMockEvent(EVENTS.jobsSummary, {
      ...idle,
      queued: [1, 0, 0, 0],
      phases: [{ phase: "verify", queued: 1, running: 0, done: 0, failed: 0 }],
    }),
  );
  expect(status.title).toContain("扫描：已发现 7 本");
  expect(button).toHaveProperty("disabled", true);
  scanning = false;
  await act(() => emitMockEvent(EVENTS.jobsSummary, idle));
  expect(status.dataset.state).toBe("idle");
  await waitFor(() => expect(button).toHaveProperty("disabled", false));
});

test("根目录在初始校验结束后重新启用扫描按钮", async () => {
  const mock = createLibraryMock(1, lifetime.signal);
  let scanning = true;
  const idle = mock("jobs_summary") as JobsSummary;
  mockIPC(
    (name, payload) => {
      if (name === "roots_list") {
        return (mock(name, payload) as RootDto[]).map((root) => ({
          ...root,
          scanning: root.id === 1 && scanning,
        }));
      }
      if (name === "jobs_summary") {
        return {
          ...idle,
          running: 1,
          phases: [
            { phase: "verify", queued: 0, running: 1, done: 0, failed: 0 },
          ],
        } satisfies JobsSummary;
      }
      if (name === "covers_set_viewport") return null;
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "文件夹" }));
  fireEvent.click(screen.getByRole("button", { name: "根目录" }));
  const article = (
    await screen.findByRole("heading", { name: "示例资料库" })
  ).closest("article")!;
  const action = within(article).getByRole("button", { name: "全量扫描" });
  await screen.findByRole("progressbar", { name: "校验 0 / 1" });
  expect(action).toHaveProperty("disabled", true);

  scanning = false;
  await act(() => emitMockEvent(EVENTS.jobsSummary, idle));
  await waitFor(() => expect(action).toHaveProperty("disabled", false));
});

test("空资料库扫描时累加各根目录发现的本数", async () => {
  const mock = createLibraryMock(0, lifetime.signal);
  mockIPC(mock, { shouldMockEvents: true });
  const first = mock("roots_add", { args: { path: "Z:/合成甲" } }) as RootDto;
  const second = mock("roots_add", { args: { path: "Z:/合成乙" } }) as RootDto;
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByRole("heading", { name: "正在扫描资料库…已发现 0 本" });
  await act(async () => {
    for (const [root, found] of [
      [first, 2],
      [second, 3],
    ] as const) {
      await emitMockEvent(EVENTS.scanProgress, {
        jobId: root.id,
        rootId: root.id,
        mode: "full",
        phase: "listing",
        dirsDone: 0,
        dirsTotal: null,
        editionsFound: found,
      });
    }
  });
  expect(
    screen.getByRole("heading", { name: "正在扫描资料库…已发现 5 本" }),
  ).toBeTruthy();
});

test("界面日志只记录 IPC 错误码和重试标记，日志命令失败不会递归报告", async () => {
  const mock = createLibraryMock(0, lifetime.signal);
  const failure = {
    code: "io",
    message: "打开失败",
    detail: "合成的底层详情",
    retryable: true,
  } satisfies IpcError;
  const invoke = vi.fn((name: string, payload: Parameters<typeof mock>[1]) => {
    if (name === "app_open_logs" || name === "app_log") throw failure;
    return mock(name, payload);
  });
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "设置" }));
  fireEvent.click(
    await screen.findByRole("button", { name: "打开日志文件夹" }),
  );
  expect(await screen.findByRole("alert")).toHaveProperty(
    "textContent",
    "打开失败",
  );
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("app_log", {
      args: { level: "warn", message: "ui 错误 code=io retryable=true" },
    }),
  );
  expect(invoke.mock.calls.filter(([name]) => name === "app_log")).toHaveLength(
    1,
  );
  expect(screen.getAllByRole("alert")).toHaveLength(1);
});

test("界面日志只记录普通异常的名称", async () => {
  const invoke = vi.fn(() => null);
  mockIPC(invoke);
  const addNotice = vi.fn();
  reportFailure(new TypeError("合成的私人名称"), addNotice);
  expect(addNotice).toHaveBeenCalledWith("未知错误", {
    code: "internal",
    detail: "TypeError: 合成的私人名称",
    message: "未知错误",
    retryable: false,
  });
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("app_log", {
      args: { level: "warn", message: "ui 异常 TypeError" },
    }),
  );
});

test("界面日志省略调用方设置的异常名称", async () => {
  const invoke = vi.fn(() => null);
  mockIPC(invoke);
  const failure = new TypeError("合成异常");
  failure.name = "合成目录名";

  reportFailure(failure, vi.fn());

  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("app_log", {
      args: { level: "warn", message: "ui 异常 Error" },
    }),
  );
});

function folderPageMock(failure?: IpcError) {
  const mock = createLibraryMock(1, lifetime.signal);
  const setRule = vi.fn((payload: Parameters<typeof mock>[1]) => {
    if (failure) throw failure;
    return mock("folder_rule_set", payload);
  });
  mockIPC(
    (command, payload) =>
      command === "folder_rule_set" ? setRule(payload) : mock(command, payload),
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "文件夹" }));
  fireEvent.click(screen.getByRole("button", { name: "文件夹含义" }));
  return setRule;
}

test("显示文件夹建议，可采用或更改当前含义", async () => {
  const write = folderPageMock();
  expect(await screen.findByText("建议：展会")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "采用" }));
  await waitFor(() => expect(screen.queryByText("建议：展会")).toBeNull());
  expect(write).toHaveBeenLastCalledWith({
    args: {
      rootId: expect.any(Number),
      relPath: "C199",
      meaning: "event",
      value: null,
    },
  });
  fireEvent.change(screen.getByRole("combobox", { name: "C199的含义" }), {
    target: { value: "rating" },
  });
  expect(write).toHaveBeenLastCalledWith({
    args: {
      rootId: expect.any(Number),
      relPath: "C199",
      meaning: "rating",
      value: "6",
    },
  });
  expect(await screen.findByRole("group", { name: "评分" })).toBeTruthy();
});

test("全部采用显示数量，取消时不保存，确认后只写入没有规则的目录", async () => {
  const write = folderPageMock();
  await screen.findByText("建议：展会");
  const bulk = screen.getByRole("button", { name: "全部采用建议" });
  fireEvent.click(bulk);
  expect(
    await screen.findByText("将为 1 个尚未设置规则的目录采用建议。"),
  ).toBeTruthy();
  expect(write).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "取消" }));
  expect(write).not.toHaveBeenCalled();
  fireEvent.click(bulk);
  fireEvent.click(await screen.findByRole("button", { name: "确认采用" }));
  await waitFor(() => expect(screen.queryByText("建议：展会")).toBeNull());
  expect(write).toHaveBeenCalledTimes(1);
  fireEvent.click(bulk);
  expect(await screen.findByText("没有尚未设置规则的建议")).toBeTruthy();
  expect(write).toHaveBeenCalledTimes(1);
});

test("文件夹规则保存失败后显示错误并保留建议", async () => {
  folderPageMock({
    code: "database",
    message: "规则保存失败",
    retryable: false,
    detail: null,
  });
  fireEvent.click(await screen.findByRole("button", { name: "采用" }));
  expect(await screen.findByText("规则保存失败")).toBeTruthy();
  expect(screen.getByText("建议：展会")).toBeTruthy();
});

test("状态栏显示后台正在应用文件夹规则", async () => {
  folderPageMock();
  await screen.findByText("建议：展会");
  const summary = {
    queued: [0, 0, 1, 0] as [number, number, number, number],
    running: 0,
    failed: 0,
    paused: false,
    applyingFolderRules: false,
    phases: [],
  };
  const applying = { ...summary, applyingFolderRules: true };
  await act(() => emitMockEvent(EVENTS.jobsSummary, applying));
  expect(screen.getByText("正在应用文件夹规则")).toBeTruthy();
  await act(() => emitMockEvent(EVENTS.jobsSummary, summary));
  expect(screen.queryByText("正在应用文件夹规则")).toBeNull();
});

test("展开时才读取子目录，全部采用会检查尚未展开的分支", async () => {
  const mock = createLibraryMock(1, lifetime.signal);
  const childPaths: (string | null)[] = [];
  const written: FolderRuleArgs[] = [];
  mockIPC(
    (command, payload) => {
      if (command === "folders_list") {
        const { rootId, parent } = (payload as { args: FoldersArgs }).args;
        childPaths.push(parent);
        if (parent === null) {
          return [
            {
              rootId,
              relPath: "C199",
              name: "C199",
              kind: "category",
              bookCount: 2,
              hasChildren: true,
              rule: { meaning: "none", value: null, source: "manual" },
              suggested: { meaning: "event", value: null, source: "suggested" },
            },
          ] satisfies FolderNodeDto[];
        }
        return [
          {
            rootId,
            relPath: "C199/♥♥",
            name: "♥♥",
            kind: "category",
            bookCount: 2,
            hasChildren: false,
            rule: null,
            suggested: { meaning: "rating", value: "8", source: "suggested" },
          },
        ] satisfies FolderNodeDto[];
      }
      if (command === "folder_rule_set") {
        written.push((payload as { args: FolderRuleArgs }).args);
        return 1;
      }
      return mock(command, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "文件夹" }));
  fireEvent.click(screen.getByRole("button", { name: "文件夹含义" }));
  const expand = await screen.findByRole("button", { name: "展开 C199" });
  expect(childPaths).toEqual([null]);
  fireEvent.click(expand);
  expect(await screen.findByText("建议：评分 · 8 分")).toBeTruthy();
  expect(childPaths).toEqual([null, "C199"]);
  fireEvent.click(screen.getByRole("button", { name: "收起 C199" }));
  fireEvent.click(screen.getByRole("button", { name: "全部采用建议" }));
  expect(
    await screen.findByText("将为 1 个尚未设置规则的目录采用建议。"),
  ).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "确认采用" }));
  await waitFor(() =>
    expect(written).toEqual([
      {
        rootId: expect.any(Number),
        relPath: "C199/♥♥",
        meaning: "rating",
        value: "8",
      },
    ]),
  );
});
test("侧栏拉手独立切换，底部只有主题和设置", async () => {
  mockIPC(createLibraryMock(10, lifetime.signal), { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByRole("listbox", { name: "封面墙" });
  const toggle = screen.getByRole("button", { name: "收起侧栏" });
  const sidebar = toggle.parentElement!;
  expect(sidebar.matches(".sidebar")).toBe(true);
  expect(toggle.matches(".sidebar-edge-toggle")).toBe(true);
  expect(
    Array.from(sidebar.querySelectorAll(".sidebar-actions button"), (b) =>
      b.getAttribute("aria-label"),
    ),
  ).toEqual([
    expect.stringMatching(/^切换到[深浅]色$/),
    "跨端访问",
    "设置",
    expect.stringMatching(/^后台状态/),
  ]);
  fireEvent.click(toggle);
  await waitFor(() => expect(sidebar.dataset.collapsed).toBe("true"));
  fireEvent.click(screen.getByRole("button", { name: "展开侧栏" }));
  await waitFor(() => expect(sidebar.dataset.collapsed).toBe("false"));
});

test("减少透明度随系统切换标题栏，关闭时恢复用户材质", async () => {
  const media = Object.assign(new EventTarget(), { matches: true });
  const matchMedia = vi.fn(() => media);
  vi.stubGlobal("matchMedia", matchMedia);
  try {
    const mock = createLibraryMock(0, lifetime.signal);
    const caption = vi.fn();
    let resolveMica!: (value: boolean) => void;
    mockIPC(
      (command, payload) => {
        if (command === "sync_caption") {
          caption(payload);
          if (payload && "backdrop" in payload && payload.backdrop === "mica")
            return new Promise<boolean>((resolve) => {
              resolveMica = resolve;
            });
        }
        return mock(command, payload);
      },
      { shouldMockEvents: true },
    );
    const { unmount } = render(<App />);
    const { dataset } = document.documentElement;
    expect(matchMedia).toHaveBeenCalledWith(
      "(prefers-reduced-transparency: reduce)",
    );
    expect(caption).toHaveBeenLastCalledWith({
      dark: true,
      backdrop: "solid",
      sharpCorners: false,
    });
    expect(dataset.surface).toBe("solid");
    act(() => writeUiPref("surfaceStyle", "mica"));
    expect(caption).toHaveBeenLastCalledWith({
      dark: true,
      backdrop: "solid",
      sharpCorners: false,
    });
    expect(dataset.surface).toBe("solid");
    async function change(matches: boolean) {
      media.matches = matches;
      await act(async () => {
        media.dispatchEvent(new Event("change"));
      });
    }
    await change(false);
    expect(caption).toHaveBeenLastCalledWith({
      dark: true,
      backdrop: "mica",
      sharpCorners: false,
    });
    expect(dataset.surface).toBe("mica");
    await change(true);
    await waitFor(() =>
      expect(caption.mock.calls.at(-1)?.[0].backdrop).toBe("solid"),
    );
    expect(caption).toHaveBeenLastCalledWith({
      dark: true,
      backdrop: "solid",
      sharpCorners: false,
    });
    expect(dataset.surface).toBe("solid");
    await act(async () => resolveMica(true));
    expect(dataset.nativeBackdrop).toBe("false");
    unmount();
    caption.mockClear();
    await change(false);
    expect(caption).not.toHaveBeenCalled();
  } finally {
    vi.unstubAllGlobals();
  }
});

test("顶栏拖动区和窗口按钮分离，尺寸变更同步还原按钮", async () => {
  mockWindows("main");
  const mock = createLibraryMock(0, lifetime.signal);
  let maximized = false;
  const actions: string[] = [];
  mockIPC(
    (command, payload) => {
      if (command === "plugin:window|is_maximized") return maximized;
      if (command.startsWith("plugin:window|")) {
        actions.push(command);
        return null;
      }
      return mock(command, payload);
    },
    { shouldMockEvents: true },
  );
  const { container } = render(<App />);
  expect(
    container.querySelector(
      '.top-bar[data-tauri-drag-region] .brand[data-tauri-drag-region="deep"] h1',
    ),
  ).toBeTruthy();
  const controls = within(
    container.querySelector<HTMLElement>(".window-controls")!,
  );
  const brand = container.querySelector(".top-bar .brand-icon img");
  expect(brand?.getAttribute("src")).toBe(appIcon);
  expect(brand?.getAttribute("alt")).toBe("");
  expect(
    controls
      .getByRole("button", { name: "最小化" })
      .querySelector("svg")
      ?.getAttribute("data-icon"),
  ).toBe("minimize");
  expect(
    controls.getByRole("button", { name: "最小化" }).dataset.tauriDragRegion,
  ).toBeUndefined();
  fireEvent.click(controls.getByRole("button", { name: "最小化" }));
  fireEvent.click(controls.getByRole("button", { name: "最大化" }));
  maximized = true;
  await act(async () => {
    await getCurrentWindow().emit("tauri://resize", {
      width: 1200,
      height: 800,
    });
  });
  fireEvent.click(await controls.findByRole("button", { name: "还原" }));
  fireEvent.click(controls.getByRole("button", { name: "关闭窗口" }));
  expect(actions).toEqual([
    "plugin:window|minimize",
    "plugin:window|toggle_maximize",
    "plugin:window|toggle_maximize",
    "plugin:window|close",
  ]);
});

test("资料库重置刷新顶栏根目录统计", async () => {
  const mock = createLibraryMock(1, lifetime.signal);
  const roots = vi.fn(() => mock("roots_list"));
  mockIPC(
    (command, payload) =>
      command === "roots_list" ? roots() : mock(command, payload),
    { shouldMockEvents: true },
  );
  render(<App />);
  await waitFor(() => expect(roots).toHaveBeenCalled());
  roots.mockClear();
  await act(() =>
    emitMockEvent(EVENTS.libraryChanged, {
      added: [],
      updated: [],
      removed: [],
      reset: true,
    }),
  );
  await waitFor(() => expect(roots).toHaveBeenCalled());
});

test("快捷跨端入口打开设置并平滑定位", async () => {
  mockIPC(createLibraryMock(1, lifetime.signal), { shouldMockEvents: true });
  const scroll = vi.fn();
  const prior = HTMLElement.prototype.scrollIntoView;
  HTMLElement.prototype.scrollIntoView = scroll;
  try {
    render(<App />);
    fireEvent.click(await screen.findByTitle("跨端访问"));
    fireEvent.click(await screen.findByText("打开完整设置"));
    await waitFor(() =>
      expect(scroll).toHaveBeenCalledWith({
        behavior: "smooth",
        block: "start",
      }),
    );
  } finally {
    HTMLElement.prototype.scrollIntoView = prior;
  }
});

test.each(["false", "true"] as const)(
  "作者筛选跳转后重新打开应用仍保留原全局 filterBarOpen=%s 偏好",
  async (initialPref) => {
    localStorage.setItem(samplePrefix + "filterBarOpen", initialPref);
    mockIPC(createLibraryMock(3, lifetime.signal), { shouldMockEvents: true });
    const first = render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "资料库" }));
    fireEvent.click(await screen.findByText("サンプル作品 00001"));
    const drawer = within(
      await screen.findByRole("dialog", { name: "作品摘要" }),
    );
    fireEvent.click(drawer.getByRole("button", { name: "筛选 Tag 示例作者" }));
    expect(screen.queryByRole("region", { name: "筛选条件" })).toBeNull();
    expect(
      screen.getByRole("button", { name: "移除条件 包含 作者：示例作者" }),
    ).toBeTruthy();
    expect(localStorage.getItem(samplePrefix + "filterBarOpen")).toBe(
      initialPref,
    );

    first.unmount();
    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "资料库" }));
    expect(
      (await screen.findByRole("button", { name: /^筛选/ })).getAttribute(
        "aria-expanded",
      ),
    ).toBe(initialPref);
    if (initialPref === "true") {
      expect(screen.getByRole("region", { name: "筛选条件" })).toBeTruthy();
    } else {
      expect(screen.queryByRole("region", { name: "筛选条件" })).toBeNull();
    }
  },
);

test("同文断开各有详情，标签原号重试只替换本次错误，原词另行解除", async () => {
  const mock = createLibraryMock(3, lifetime.signal);
  const attempts: unknown[] = [];
  let raw = 0;
  const denied = {
    code: "io",
    retryable: true,
    message: "合成断开",
    detail: "同一个宿主错误",
  };
  mockIPC(
    (name, payload) => {
      if (name === "reading_tags_configure") {
        attempts.push(structuredClone(payload));
        if (attempts.length === 1) throw denied;
      }
      if (name === "local_mapping_save" && ++raw === 2) throw denied;
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  const status = await commands.localImportStatus();
  const libraryUid = status.libraryUid;
  await commands.localImportSave({
    libraryUid,
    enabled: true,
    onScan: false,
    confirmAuto: true,
    rules: { ...status.rules, content: "auto" },
  });
  const reading = await commands.readingTagsGet({ workId: 1 });
  const target = reading.candidates.find((tag) => tag.name === "摄影")!;
  await commands.readingTagsSubmit({
    workId: 1,
    revision: reading.revision,
    operationId: "block",
    action: { kind: "select", action: "block", ids: [target.id] },
  });
  await commands.localMappingSave({
    libraryUid,
    revision: 0,
    cancelBatchIds: [],
    changes: [
      { rawTag: "other:摄影", name: null, namespace: null, action: "block" },
    ],
  });
  render(<App />);
  const click = async (name: string) =>
    fireEvent.click(await screen.findByRole("button", { name }));
  await click("Tag 管理");
  await click("词库与规则");
  await click("屏蔽管理");
  await click("取消屏蔽 other:摄影");
  await click("确认取消屏蔽");
  await screen.findByText("合成断开");
  await click("解除屏蔽 摄影");
  await click("确认解除");
  await screen.findByRole("button", { name: "重试提交" });
  expect(screen.getAllByText("合成断开")).toHaveLength(2);
  await click("重试提交");
  await screen.findByText("已解除标签屏蔽。");
  expect(attempts).toHaveLength(2);
  expect(attempts[0]).toEqual(attempts[1]);
  expect(screen.getAllByText("合成断开")).toHaveLength(1);
  await click("取消屏蔽 other:摄影");
  await click("确认取消屏蔽");
  await screen.findByText("暂无屏蔽记录。");
  expect(screen.queryByText("合成断开")).toBeNull();
  expect(raw).toBe(3);
});

test.each([
  ["切库", "拒绝"],
  ["切库", "成功"],
  ["改选原库", "成功"],
  ["再次切库", "拒绝"],
  ["退出", "拒绝"],
  ["退出", "成功"],
] as const)(
  "原词免确认未决时立即%s，%s 后核对离开顺序及错误归属",
  async (action, outcome) => {
    localStorage.setItem("benzi.ui.closeAction", "exit");
    const mock = createLibraryMock(3, lifetime.signal);
    mockIPC(mock, { shouldMockEvents: true });
    const catalog = await commands.librariesList();
    const first = catalog.libraries[0];
    const libraryUid = first.libraryUid;
    const other = {
      ...first,
      libraryUid: "b".repeat(32),
      order: 1,
      appearance: { ...first.appearance, displayName: "合成乙" },
    };
    await commands.localMappingSave({
      libraryUid,
      revision: 0,
      cancelBatchIds: [],
      changes: [
        { action: "block", name: null, namespace: null, rawTag: "other:摄影" },
      ],
    });
    localStorage.setItem(
      "benzi.ui.ruleConfirm." + libraryUid + ".clear.取消屏蔽",
      "true",
    );
    const order: string[] = [];
    let release!: () => void;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const failure = {
      code: "io",
      retryable: true,
      message: "规则暂未保存",
      detail: "演示",
    };
    mockIPC(
      async (name, payload) => {
        if (name === "libraries_list")
          return { ...catalog, libraries: [first, other] };
        if (name === "local_mapping_save") {
          order.push("提交");
          await gate;
          order.push(outcome);
          if (outcome === "拒绝") throw failure;
        }
        if (name === "app_window_close") {
          order.push((payload as { args: { action: string } }).args.action);
          return null;
        }
        if (name === "library_prepare") {
          order.push("切库");
          throw { ...failure, message: "模拟取消切换" };
        }
        if (name === "app_log") order.push("日志");
        return mock(name, payload);
      },
      { shouldMockEvents: true },
    );
    render(<App />);
    const click = async (name: string) =>
      fireEvent.click(await screen.findByRole("button", { name }));
    await click("Tag 管理");
    await click("词库与规则");
    await click("屏蔽管理");
    await click("取消屏蔽 other:摄影");
    await waitFor(() => expect(order).toContain("提交"));
    async function choose(name: string) {
      await click("切换资料库");
      fireEvent.click(await screen.findByRole("menuitemradio", { name }));
      await act(async () => {
        await Promise.resolve();
      });
    }
    if (action === "退出")
      await act(() => emitMockEvent(EVENTS.appCloseRequested, null));
    else {
      await choose("合成乙");
      if (action === "再次切库") await choose("合成乙");
      if (action === "改选原库") await choose("默认资料库");
    }
    const prior = [...order];
    await act(async () => release());
    await waitFor(() => expect(order).toContain(outcome));
    expect(prior).toEqual(["提交"]);
    const expected = ["提交", outcome];
    if (outcome === "拒绝") {
      expect(screen.getAllByText(failure.message)).toHaveLength(1);
      expected.push("日志");
    }
    if (action === "退出")
      expected.push(outcome === "成功" ? "exit" : "cancel");
    if (action === "再次切库" || (action === "切库" && outcome === "成功")) {
      await screen.findByText("模拟取消切换");
      expected.push("切库", "日志");
    }
    expect(order).toEqual(expected);
    await waitFor(() =>
      expect(screen.getByRole("status", { name: "原词屏蔽" }).textContent).toBe(
        outcome === "成功" ? "0 条" : "1 条",
      ),
    );
  },
);
