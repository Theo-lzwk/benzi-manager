import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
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
import { App } from "./App";
import {
  commands,
  EVENTS,
  onEvent,
  type ScanSummary,
  type AppInfo,
  type AddRootArgs,
  type IpcError,
  type RootDto,
  type WorkDetail,
} from "./ipc";
import { emitMockEvent } from "./ipc/mockEvents";
import { createLibraryMock } from "./mocks/libraryMock";

let lifetime: AbortController;

beforeEach(() => {
  lifetime = new AbortController();
});

afterEach(() => {
  lifetime.abort();
  cleanup();
  clearMocks();
});

test("显示版本和只读设置，深浅主题可切换", async () => {
  const mock = createLibraryMock(0, lifetime.signal);
  const info: AppInfo = {
    version: "9.9.9-test",
    dataDir: "テスト/数据",
    library: null,
    libraryReadable: false,
    schemaVersion: 1,
    services: { state: "ready", error: null },
  };
  mockIPC(
    (command, payload) =>
      command === "app_info" ? info : mock(command, payload),
    { shouldMockEvents: true },
  );
  render(<App />);
  expect(
    await screen.findByRole("heading", { name: "本子管理器 v9.9.9-test" }),
  ).toBeTruthy();
  expect(
    await screen.findByRole("heading", { name: "添加你的第一个资料库文件夹" }),
  ).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "设置" }));
  expect(screen.getByText(info.dataDir)).toBeTruthy();
  expect(await screen.findByText("扫描线程数")).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: "切换到浅色" }));
  expect(document.documentElement.dataset.theme).toBe("light");
  fireEvent.click(screen.getByRole("button", { name: "切换到深色" }));
  expect(document.documentElement.dataset.theme).toBe("dark");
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
        path,
        lastKnownPath: path,
        online: true,
        enabled: true,
        editionCount: 0,
        missingCount: 0,
        lastFullScanAt: null,
        lastCheckAt: null,
        scanning: false,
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
  fireEvent.click(screen.getByRole("button", { name: "根目录" }));
  const offline = (
    await screen.findByRole("heading", { name: "示例归档" })
  ).closest("article")!;
  expect(within(offline).getByText("离线")).toBeTruthy();
  expect(within(offline).getByText("Y:/示例归档")).toBeTruthy();

  const path = screen.getByRole("textbox", { name: "添加资料库文件夹" });
  fireEvent.change(path, { target: { value: "X:/示例资料库" } });
  fireEvent.click(screen.getByRole("button", { name: "添加" }));
  expect(await screen.findByRole("alert", { name: "" })).toHaveProperty(
    "textContent",
    "该根目录已存在",
  );

  fireEvent.click(screen.getByRole("button", { name: "浏览…" }));
  await waitFor(() => expect(path).toHaveProperty("value", "Z:/示例新增目录"));
  expect(invoke).toHaveBeenCalledWith("plugin:dialog|open", {
    options: { directory: true, multiple: false },
  });
  fireEvent.click(screen.getByRole("button", { name: "添加" }));
  const article = (
    await screen.findByRole("heading", { name: "示例新增目录" })
  ).closest("article")!;

  fireEvent.click(within(article).getByRole("button", { name: "删除" }));
  let dialog = screen.getByRole("dialog");
  expect(
    within(dialog).getByText("只删除本程序里的记录，不会删除硬盘上的文件。"),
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
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  const drawer = await screen.findByRole("dialog", { name: "作品详情" });
  const input = await within(drawer).findByRole("combobox", {
    name: "标签名称",
  });
  fireEvent.change(input, { target: { value: "待" } });
  expect(
    await within(drawer).findByRole("option", { name: "待读 0" }),
  ).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith("tags_list", {
    args: { namespace: "personal", prefix: "待", limit: 8 },
  });
  fireEvent.keyDown(input, { key: "ArrowDown" });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(
    await within(drawer).findByRole("button", { name: "删除标签 待读" }),
  ).toBeTruthy();
  await waitFor(() => expect(input).toHaveProperty("value", ""));
  expect(invoke).toHaveBeenCalledWith("work_add_tag", {
    args: { workId: 1, namespace: "personal", name: "待读" },
  });

  fireEvent.click(
    within(drawer).getByRole("button", { name: "删除标签 示例作者" }),
  );
  const dialog = screen.getByRole("dialog", { name: "删除标签「示例作者」" });
  expect(
    within(dialog).getByText("删除后，以后不会再自动加回此标签。"),
  ).toBeTruthy();
  expect(
    invoke.mock.calls.filter(([name]) => name === "work_remove_tag"),
  ).toHaveLength(0);
  fireEvent.click(within(dialog).getByRole("button", { name: "删除标签" }));
  expect(
    within(drawer).queryByRole("button", { name: "删除标签 示例作者" }),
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
    await within(drawer).findByRole("button", { name: "删除标签 示例作者" }),
  ).toBeTruthy();
  expect(within(drawer).getByRole("alert").textContent).toBe("标签写入失败");
  const detail = mock("work_get", { args: { workId: 1 } }) as WorkDetail;
  expect(detail.tags.some((tag) => tag.tag.name === "待读")).toBe(true);
});

test("详情可打开查看器且 Esc 返回详情，离线详情保留封面并禁用打开", async () => {
  mockIPC(createLibraryMock(15, lifetime.signal), { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  const drawer = await screen.findByRole("dialog", { name: "作品详情" });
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
  fireEvent.click(within(drawer).getByRole("button", { name: "关闭详情" }));
  const grid = within(screen.getByRole("listbox", { name: "封面墙" }));
  await waitFor(() => fireEvent.click(grid.getByText("サンプル作品 00013")));
  const offline = within(
    await screen.findByRole("dialog", { name: "作品详情" }),
  );
  expect(await offline.findByText("请接上硬盘")).toBeTruthy();
  expect(
    offline.getByRole<HTMLButtonElement>("button", { name: "打开" }).disabled,
  ).toBe(true);
  expect(offline.getByRole("img")).toBeTruthy();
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
    const footer = within(
      screen.getByRole("contentinfo", { name: "后台状态" }),
    );
    await act(() =>
      emitMockEvent(EVENTS.appServices, { state: "failed", error }),
    );
    expect(footer.queryByText(/后台服务启动失败/)).toBeNull();
    await act(async () =>
      respond({
        ...info,
        services: { state, error: state === "failed" ? error : null },
      }),
    );

    expect(!!footer.queryByText("正在启动后台服务…")).toBe(
      state === "starting",
    );
    expect(!!footer.queryByText("后台服务启动失败：" + error.message)).toBe(
      state === "failed",
    );
    await act(() =>
      emitMockEvent(EVENTS.appServices, { state: "failed", error }),
    );
    const summary = footer.getByText("后台服务启动失败：" + error.message);
    const details = summary.closest("details");
    expect(details?.open).toBe(false);
    fireEvent.click(summary);
    expect(details?.open).toBe(true);
    expect(details?.querySelector("code")?.textContent).toBe("io");
    await act(() =>
      emitMockEvent(EVENTS.appServices, { state: "ready", error: null }),
    );
    expect(footer.queryByText(/后台服务启动失败|正在启动后台服务/)).toBeNull();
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
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  const drawer = screen.getByRole("dialog", { name: "作品详情" });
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
  await within(drawer).findByRole("alert");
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
  fireEvent.click(await screen.findByText("サンプル作品 00001"));
  const drawer = screen.getByRole("dialog", { name: "作品详情" });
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
  expect(within(drawer).getByLabelText("当前评分").textContent).toBe(
    "4.5 / 10",
  );
  expect(within(drawer).getByText("来自文件夹")).toBeTruthy();
  expect(within(drawer).getByRole("alert").textContent).toBe("评分写入失败");
});

test("扫描与任务事件更新底栏，扫描结束后清除扫描状态", async () => {
  mockIPC(createLibraryMock(10, lifetime.signal), { shouldMockEvents: true });
  render(<App />);
  await screen.findByRole("listbox", { name: "封面墙" });
  const footer = screen.getByRole("contentinfo", { name: "后台状态" });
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
    });
  });
  expect(within(footer).getByText("扫描中 3 个目录")).toBeTruthy();
  expect(within(footer).getByText("可见封面排队 8 个")).toBeTruthy();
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
  expect(within(footer).getByText("扫描空闲")).toBeTruthy();
});
