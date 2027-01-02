import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../../App";
import {
  sampleLibrary,
  samplePrefix,
  sampleDesktop,
} from "../../mocks/desktop";
import { createLibraryMock } from "../../mocks/libraryMock";
import {
  type DesktopLibraries,
  type DesktopLibrary,
  type LibraryManagement,
} from "../../ipc";
import { readUiPref } from "../../state/uiPrefs";
import { LibraryDefaults } from "./LibraryDefaults";

const uid = "b".repeat(32);
const first: DesktopLibrary = {
  libraryUid: sampleLibrary.libraryUid,
  dataGeneration: "1",
  appearance: {
    displayName: "北馆",
    preset: "doujin",
    theme: null,
    icon: "book",
  },
  order: 0,
  workCount: "5",
  offline: false,
  unavailable: null,
};
const second: DesktopLibrary = {
  ...first,
  libraryUid: uid,
  order: 1,
  offline: true,
  workCount: "32",
  appearance: { ...first.appearance, displayName: "南馆", preset: "manga" },
};
const button = (name: string) => screen.getByRole("button", { name });
let abort: AbortController;
afterEach(() => {
  abort?.abort();
  cleanup();
  vi.restoreAllMocks();
  clearMocks();
  localStorage.clear();
  sessionStorage.clear();
});

async function mount() {
  abort = new AbortController();
  const fallback = createLibraryMock(0, abort.signal);
  let catalog: DesktopLibraries = {
    revision: "8",
    context: sampleLibrary,
    lastUid: sampleLibrary.libraryUid,
    startup: "last",
    libraries: [first, second],
  };
  const invoked: string[] = [];
  const edits: LibraryManagement[] = [];
  const invoke = vi.fn((cmd: string, payload?: unknown) => {
    invoked.push(cmd);
    if (cmd === "libraries_list") return catalog;
    if (cmd === "libraries_manage") {
      const args = (payload as { args: LibraryManagement }).args;
      edits.push(args);
      const { operation } = args;
      let libraries = catalog.libraries;
      if ("create" in operation)
        libraries = [
          ...libraries,
          {
            ...first,
            libraryUid: "c".repeat(32),
            appearance: operation.create,
          },
        ];
      if ("update" in operation)
        libraries = libraries.map((item) =>
          item.libraryUid === operation.update.libraryUid
            ? { ...item, appearance: operation.update.appearance }
            : item,
        );
      if ("reorder" in operation)
        libraries = operation.reorder.map((id) =>
          libraries.find((item) => item.libraryUid === id)!,
        );
      catalog = {
        ...catalog,
        libraries,
        revision: String(Number(catalog.revision) + 1),
        startup: "startup" in operation ? operation.startup : catalog.startup,
      };
      return catalog;
    }
    if (cmd === "library_detach_preview")
      return {
        token: "preview",
        revision: catalog.revision,
        libraryUid: uid,
        displayName: "南馆",
        activeJobs: "2",
        remoteSessions: "1",
        current: false,
        lastLibrary: false,
      };
    if (
      cmd === "library_detach" &&
      (payload as { args: { confirmed: boolean } }).args.confirmed
    )
      throw {
        code: "busy",
        message: "后台任务未结束",
        detail: null,
        retryable: true,
      };
    if (cmd === "library_detach") return null;
    if (cmd === "window_bootstrap") return sampleDesktop;
    return fallback(cmd, payload as Parameters<typeof fallback>[1]);
  });
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  await screen.findByText("北馆");
  const trigger = button("切换资料库");
  fireEvent.keyDown(trigger, { key: "ArrowDown" });
  const current = screen.getByRole("menuitemradio", { name: "北馆" });
  return { invoke, edits, invoked, trigger, current };
}

test("当前勾选、离线索引数、键盘和关闭焦点，不查询书架或切换", async () => {
  const { invoked, trigger, current } = await mount();
  expect(current.getAttribute("aria-checked")).toBe("true");
  expect(document.activeElement).toBe(current);
  expect(trigger.closest("[data-tauri-drag-region=deep]")).toBeNull();
  fireEvent.keyDown(current, { key: "ArrowDown" });
  const other = screen.getByRole("menuitemradio", { name: "南馆" });
  expect(document.activeElement).toBe(other);
  expect(other.textContent).toContain("离线 · 索引 32 部");
  const start = invoked.length;
  fireEvent.keyDown(other, { key: "Escape" });
  expect(screen.queryByRole("menu")).toBeNull();
  expect(document.activeElement).toBe(trigger);
  expect(invoked.slice(start)).not.toContain("library_query");
  expect(invoked).not.toContain("library_prepare");
});

test("创建空库需非空名称，稍后添加不自动打开、扫描或共享", async () => {
  const { invoked, edits } = await mount();
  fireEvent.click(screen.getByRole("menuitem", { name: "新建资料库" }));
  const input = await screen.findByRole("textbox", { name: "资料库名称" });
  fireEvent.change(input, { target: { value: "   " } });
  expect(button("创建资料库")).toHaveProperty("disabled", true);
  fireEvent.change(input, { target: { value: "  西馆 " } });
  fireEvent.click(button("电子书"));
  fireEvent.click(button("创建资料库"));
  await screen.findByRole("button", { name: "打开并添加根目录" });
  fireEvent.click(button("稍后添加"));
  expect(edits).toEqual([
    {
      revision: "8",
      operation: {
        create: {
          displayName: "西馆",
          theme: null,
          icon: "book",
          preset: "ebook",
        },
      },
    },
  ]);
  for (const name of ["roots_add", "library_prepare", "remote_start"])
    expect(invoked).not.toContain(name);
});

test("排序、启动项和非当前库改名沿用新修订，只清目标库主题覆盖", async () => {
  const { edits } = await mount();
  localStorage.setItem(samplePrefix + "theme", "dark");
  const key = "benzi.ui.library." + uid + ".theme";
  localStorage.setItem(key, "dark");
  fireEvent.click(screen.getByRole("menuitem", { name: "管理资料库" }));
  fireEvent.click(button("上移 南馆"));
  await waitFor(() =>
    expect(button("下移 南馆")).toHaveProperty("disabled", false),
  );
  fireEvent.change(screen.getByRole("combobox", { name: "启动时打开" }), {
    target: { value: uid },
  });
  await waitFor(() => expect(edits.length).toBe(2));
  fireEvent.click(button("编辑 南馆"));
  fireEvent.change(screen.getByRole("textbox", { name: "资料库名称" }), {
    target: { value: "新南馆" },
  });
  fireEvent.change(screen.getByRole("combobox", { name: "资料库主题" }), {
    target: { value: "light" },
  });
  fireEvent.click(button("保存更改"));
  await screen.findByRole("button", { name: "编辑 新南馆" });
  expect(edits).toEqual([
    { revision: "8", operation: { reorder: [uid, first.libraryUid] } },
    { revision: "9", operation: { startup: { fixed: uid } } },
    {
      revision: "10",
      operation: {
        update: {
          libraryUid: uid,
          appearance: {
            ...second.appearance,
            displayName: "新南馆",
            theme: "light",
          },
        },
      },
    },
  ]);
  expect(localStorage.getItem(key)).toBeNull();
  expect(localStorage.getItem(samplePrefix + "theme")).toBe("dark");
});

test("移除展示影响，取消消费预览，失败后重新核实窗口", async () => {
  const { invoke, invoked } = await mount();
  fireEvent.click(screen.getByRole("menuitem", { name: "管理资料库" }));
  fireEvent.click(button("从列表移除 南馆"));
  await screen.findByText(/任务 2 个，设备会话 1 个/);
  fireEvent.click(button("取消"));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("library_detach", {
      args: {
        confirmed: false,
        token: "preview",
        revision: "8",
        libraryUid: uid,
      },
    }),
  );
  expect(invoked).not.toContain("window_bootstrap");
  fireEvent.click(button("从列表移除 南馆"));
  fireEvent.click(await screen.findByRole("button", { name: "确认移除" }));
  await screen.findByText(/请等待后台任务结束/);
  expect(invoked).toContain("window_bootstrap");
  expect(
    invoked.filter((name) => name === "library_detach_preview"),
  ).toHaveLength(2);
});

test("全局默认不覆盖本库决策，取消覆盖立即继承", () => {
  render(<LibraryDefaults />);
  fireEvent.click(button("管理默认值"));
  const select = (suffix: string, value: string) =>
    fireEvent.change(
      screen.getByRole("combobox", { name: "阅读方向 · " + suffix }),
      { target: { value } },
    );
  select("本库覆盖", "ltr");
  select("全局默认", "rtl");
  expect(readUiPref("reader.direction")).toBe("ltr");
  select("本库覆盖", "");
  expect(readUiPref("reader.direction")).toBe("rtl");
  expect(localStorage.getItem(samplePrefix + "reader.direction")).toBeNull();
});
test("同名创建提示，按位置与预设区分同名库，移除确认沿用同一名称", async () => {
  const { invoke } = await mount();
  fireEvent.click(screen.getByRole("menuitem", { name: "管理资料库" }));
  fireEvent.click(button("新建资料库"));
  fireEvent.change(screen.getByRole("textbox", { name: "资料库名称" }), {
    target: { value: "南馆" },
  });
  expect(screen.getByText(/已有同名资料库/)).toBeTruthy();
  fireEvent.click(button("创建资料库"));
  await screen.findByText(/第 3 项 · 本子 · 南馆/);
  fireEvent.click(button("关闭资料库管理"));
  expect(button("编辑 第 3 项 · 本子 · 南馆")).toBeTruthy();
  fireEvent.click(button("从列表移除 第 2 项 · 漫画 · 南馆"));
  const confirmation = await screen.findByRole("dialog", {
    name: "从列表移除",
  });
  expect(confirmation.textContent).toContain(
    "将「第 2 项 · 漫画 · 南馆」从列表移除？原文件、索引、备份和根目录归属都会保留。",
  );
  expect(invoke).toHaveBeenCalledWith("library_detach_preview", {
    args: { revision: "9", libraryUid: uid },
  });
});
