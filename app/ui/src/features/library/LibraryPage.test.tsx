import { sampleLibrary, samplePrefix, sampleQuery } from "../../mocks/desktop";
import { withDeparture, readScene } from "../../state/departure";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  createEvent,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { writeUiPref } from "../../state/uiPrefs";
import { App } from "../../App";
import { TILE_HEIGHT } from "../../components/VirtualGrid";
import {
  commands,
  EVENTS,
  type CardsArgs,
  type IpcError,
  type LibraryQuery,
  type LibraryQueryResult,
  type ViewportArgs,
  type WorkCard,
} from "../../ipc";
import { emitMockEvent } from "../../ipc/mockEvents";
import { createLibraryMock, previewCover } from "../../mocks/libraryMock";

let lifetime: AbortController;

beforeEach(() => {
  lifetime = new AbortController();
});

afterEach(() => {
  lifetime.abort();
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(document, "elementFromPoint");
  vi.useRealTimers();
  localStorage.clear();
});

function scroll(element: HTMLElement, top: number, width = 1024, height = 720) {
  Object.defineProperties(element, {
    clientWidth: { configurable: true, value: width },
    clientHeight: { configurable: true, value: height },
  });
  element.scrollTop = top;
  fireEvent.scroll(element);
}

function hoverTile(tile: Element, hit: Element = tile) {
  Object.defineProperty(document, "elementFromPoint", {
    configurable: true,
    value: () => hit,
  });
  fireEvent.pointerOver(tile);
}

async function library() {
  const invoke = vi.fn(createLibraryMock(150, lifetime.signal));
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  const nav = screen.getByRole("button", { name: "资料库" });
  fireEvent.click(nav);
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  await within(grid).findByText("サンプル作品 00002");
  return { invoke, nav, grid };
}

test("多选按钮切换勾选，取消或 Esc 退出", async () => {
  const { grid } = await library();
  const mode = screen.getByRole("button", { name: "多选" });
  const tile = grid.querySelector("#work-2")!;
  fireEvent.click(mode);
  expect(tile.querySelector(".selection-check")).toBeTruthy();
  fireEvent.click(tile);
  expect(tile.getAttribute("aria-selected")).toBe("true");
  expect(screen.getByText("归入系列")).toBeTruthy();
  fireEvent.click(tile);
  expect(tile.getAttribute("aria-selected")).toBe("false");
  fireEvent.keyDown(grid, { key: "Escape" });
  expect(mode.getAttribute("aria-pressed")).toBe("false");
  fireEvent.click(mode);
  fireEvent.click(tile);
  fireEvent.click(screen.getByText("取消"));
  fireEvent.click(tile, { ctrlKey: true });
  expect(mode.getAttribute("aria-pressed")).toBe("true");
  expect(tile.querySelector(".selection-check")).toBeTruthy();
  for (const text of ["归入系列", "加 Tag", "移除 Tag", "评分", "取消"]) {
    expect(screen.getByText(text).querySelector("svg")).toBeTruthy();
  }
  fireEvent.click(mode);
  expect(mode.getAttribute("aria-pressed")).toBe("false");
});
test.each(["封面墙", "文字列表"])(
  "%s 长按 450ms 进入多选，移出范围取消",
  async (view) => {
    await library();
    if (view === "文字列表")
      fireEvent.click(screen.getByRole("button", { name: view }));
    const tile = (await screen.findByText("サンプル作品 00002")).closest(
      "[id^=work-]",
    )!;
    const mode = screen.getByRole("button", { name: "多选" });
    vi.useFakeTimers();
    vi.stubGlobal("PointerEvent", MouseEvent);
    fireEvent.pointerDown(tile, { button: 0, clientX: 1 });
    fireEvent.pointerMove(tile, { clientX: 8 });
    act(() => vi.advanceTimersByTime(500));
    expect(mode.getAttribute("aria-pressed")).toBe("false");
    fireEvent.pointerDown(tile, { button: 0, clientX: 1 });
    fireEvent.blur(window);
    act(() => vi.advanceTimersByTime(450));
    expect(mode.getAttribute("aria-pressed")).toBe("false");
    fireEvent.pointerDown(tile, { button: 0, clientX: 1 });
    act(() => vi.advanceTimersByTime(449));
    expect(mode.getAttribute("aria-pressed")).toBe("false");
    act(() => vi.advanceTimersByTime(1));
    fireEvent.pointerUp(tile);
    fireEvent.click(tile);
    expect(mode.getAttribute("aria-pressed")).toBe("true");
    expect(tile.getAttribute("aria-selected")).toBe("true");
  },
);
test("切回书架加载同库同代次锚点，忽略旧代次和另一库的现场", async () => {
  const { grid } = await library();
  scroll(grid, 1320);
  await within(grid).findByText("サンプル作品 00021");
  fireEvent.click(screen.getByRole("button", { name: "多选" }));
  await act(async () => {
    await withDeparture(async () => {});
  });
  const scene = readScene();
  expect(scene.page).toBe("library");
  expect(scene.position?.top).toBe(1320);
  expect(scene.position?.id).toBeGreaterThan(1);
  cleanup();
  render(<App />);
  const next = await screen.findByRole("listbox", { name: "封面墙" });
  await waitFor(() => expect(next.scrollTop).toBe(1320));
  expect(
    screen.getByRole("button", { name: "多选" }).getAttribute("aria-pressed"),
  ).toBe("false");
  localStorage.removeItem(
    samplePrefix + "scene." + sampleLibrary.dataGeneration,
  );
  localStorage.setItem(samplePrefix + "scene.0", JSON.stringify(scene));
  localStorage.setItem(
    samplePrefix.replace(sampleLibrary.libraryUid, "b".repeat(32)) +
      "scene." +
      sampleLibrary.dataGeneration,
    JSON.stringify(scene),
  );
  expect(readScene().page).toBe("home");
});

test("切库前捕捉防抖中的搜索内容，移除旧列表锚点", async () => {
  const { grid } = await library();
  scroll(grid, 1320);
  fireEvent.change(screen.getByRole("combobox", { name: "搜索作品" }), {
    target: { value: "00003" },
  });
  await act(async () => {
    await withDeparture(async () => {});
  });
  const query = JSON.parse(
    localStorage.getItem(samplePrefix + "libraryQuery") ?? "null",
  ) as LibraryQuery;
  expect(query.text).toBe("00003");
  expect(readScene().position?.id).toBeUndefined();
});
test("书架恢复时锚点失效回到当前库列表顶部", async () => {
  localStorage.setItem(
    samplePrefix + "scene." + sampleLibrary.dataGeneration,
    JSON.stringify({
      page: "library",
      position: { id: 99999, top: 1320, view: "grid", offset: 10 },
    }),
  );
  mockIPC(createLibraryMock(150, lifetime.signal), { shouldMockEvents: true });
  render(<App />);
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  await within(grid).findByText("サンプル作品 00001");
  await act(async () => {
    await new Promise((resolve) => requestAnimationFrame(resolve));
  });
  expect(grid.scrollTop).toBe(0);
});

test("跨页保留滚动，双击侧栏资料库立即回顶", async () => {
  const { grid, nav } = await library();
  scroll(grid, 1320);
  await within(grid).findByText("サンプル作品 00021");
  fireEvent.click(screen.getByRole("button", { name: "主页" }));
  fireEvent.click(nav);
  const next = await screen.findByRole("listbox", { name: "封面墙" });
  await waitFor(() => expect(next.scrollTop).toBe(1320));
  fireEvent.doubleClick(nav);
  expect(next.scrollTop).toBe(0);
});

test("卡片快捷评分独立于打开操作，键盘每次一分、清除与滚动收起", async () => {
  const { invoke, grid } = await library();
  const trigger = () =>
    within(grid.querySelector<HTMLElement>("#work-2")!).getByRole("button", {
      name: "快捷评分",
    });
  expect(trigger().title).toBe("快捷评分");
  expect(trigger().querySelector("path")?.getAttribute("fill")).toBe(
    "currentColor",
  );
  expect(trigger().querySelector("linearGradient")).toBeNull();
  fireEvent.click(trigger());
  fireEvent.doubleClick(trigger());
  const first = screen.getByRole("button", { name: "1 颗心" });
  expect(first.title).toContain("左半");
  expect(screen.getByTitle("清除评分").querySelector("svg")).toBeTruthy();
  fireEvent.keyDown(first, { key: "End" });
  await waitFor(() => expect(trigger().textContent).toBe("10"));
  fireEvent.click(trigger());
  fireEvent.keyDown(screen.getByRole("button", { name: "1 颗心" }), {
    key: "ArrowLeft",
  });
  await waitFor(() => expect(trigger().textContent).toBe("9"));
  expect(invoke).toHaveBeenCalledWith("work_set_rating", {
    args: { workId: 2, rating: 9 },
  });
  fireEvent.click(trigger());
  fireEvent.click(screen.getByRole("button", { name: "清除评分" }));
  await waitFor(() => expect(trigger().dataset.empty).toBe("true"));
  fireEvent.click(trigger());
  fireEvent.scroll(grid);
  expect(screen.queryByRole("button", { name: "清除评分" })).toBeNull();
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("列表快捷评分支持点半心，浮层拦截删除并支持 Esc 和外部关闭", async () => {
  const { invoke } = await library();
  fireEvent.click(screen.getByRole("button", { name: "文字列表" }));
  const row = (
    await screen.findByText("サンプル作品 00003")
  ).closest<HTMLElement>(".work-row")!;
  const trigger = within(row).getByRole("button", { name: "快捷评分" });
  hoverTile(row);
  fireEvent.click(trigger);
  fireEvent.keyDown(document, { key: "Delete" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(invoke.mock.calls.some(([name]) => name === "edition_trash")).toBe(
    false,
  );
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("button", { name: "清除评分" })).toBeNull();
  fireEvent.click(trigger);
  fireEvent.click(document.body);
  expect(screen.queryByRole("button", { name: "清除评分" })).toBeNull();
  fireEvent.click(trigger);
  const heart = screen.getByRole("button", { name: "4 颗心" });
  vi.spyOn(heart, "getBoundingClientRect").mockReturnValue(
    new DOMRect(0, 0, 30, 32),
  );
  fireEvent.click(heart, { detail: 1, clientX: 6 });
  await waitFor(() =>
    expect(
      within(row).getByRole("button", { name: "快捷评分" }).textContent,
    ).toBe("7"),
  );
  expect(invoke).toHaveBeenCalledWith("work_set_rating", {
    args: { workId: 3, rating: 7 },
  });
});

test("悬停 Delete 忽略编辑、重复与弹窗，主动勾选后才免确认", async () => {
  const { invoke, grid } = await library();
  const tile = grid.querySelector("#work-2")!;
  hoverTile(tile);
  fireEvent.keyDown(document, { key: "Delete", repeat: true });
  fireEvent.keyDown(document, { key: "Delete", ctrlKey: true });
  fireEvent.keyDown(document.querySelector("input")!, { key: "Delete" });
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.keyDown(document, { key: "Delete" });
  const dialog = within(screen.getByRole("dialog", { name: "移到回收站" }));
  fireEvent.keyDown(document, { key: "Delete" });
  expect(invoke.mock.calls.some(([name]) => name === "edition_trash")).toBe(
    false,
  );
  fireEvent.click(dialog.getByRole("checkbox"));
  fireEvent.click(dialog.getByRole("button", { name: "移到回收站" }));
  await screen.findByText("已移到回收站");
  await waitFor(() => expect(tile.isConnected).toBe(false));
  hoverTile(grid.querySelector("#work-3")!);
  fireEvent.keyDown(document, { key: "Delete" });
  await screen.findByText("已将「サンプル作品 00003」移到回收站");
  expect(
    invoke.mock.calls.filter(([name]) => name === "edition_trash"),
  ).toHaveLength(2);
});

test.each([
  ["封面墙", true],
  ["封面墙", false],
  ["文字列表", true],
  ["文字列表", false],
] as const)(
  "%s 确认开关 %s，展开建议或工具栏弹层时悬停 Delete 不能越层回收",
  async (view, confirm) => {
    writeUiPref("edition.confirmDelete", confirm ? "true" : "false");
    const trash = vi.spyOn(commands, "editionTrash").mockResolvedValue(null);
    try {
      await library();
      const action = (name: string) => screen.getByRole("button", { name });
      if (view === "文字列表") fireEvent.click(action(view));
      const input = screen.getByRole("combobox", { name: "搜索作品" });
      fireEvent.input(input, { target: { value: "示" } });
      await screen.findByRole("button", { name: "包含 作者：示例作者" });
      const tile = () => document.getElementById("work-1")!;
      function protectedKey(target: Element | Document = document) {
        hoverTile(tile());
        fireEvent.keyDown(target, { key: "Delete" });
        expect(screen.queryByRole("dialog", { name: "移到回收站" })).toBeNull();
        expect(trash).not.toHaveBeenCalled();
      }
      for (const label of [
        "默认搜索",
        "只搜原词",
        "包含 作者：示例作者",
        "排除 作者：示例作者",
        "叠加 Tag",
      ]) {
        const button = action(label);
        act(() => button.focus());
        protectedKey(button);
      }
      fireEvent.click(action("叠加 Tag"));
      fireEvent.input(input, { target: { value: "作者：示" } });
      const exact = await screen.findByRole("button", {
        name: "排除 作者：示例作者",
      });
      act(() => exact.focus());
      protectedKey(exact);
      const cancel = action("取消");
      act(() => cancel.focus());
      protectedKey(cancel);
      fireEvent.keyDown(cancel, { key: "Escape" });
      act(() => input.blur());
      fireEvent.click(action("更多"));
      protectedKey();
      fireEvent.keyDown(screen.getByRole("dialog", { name: "更多" }), {
        key: "Escape",
      });
      const card = tile();
      fireEvent.click(card, { ctrlKey: true });
      fireEvent.click(action("批量加 Tag"));
      const form = screen.getByRole("dialog", { name: "批量加 Tag" });
      act(() => form.querySelector("input")?.blur());
      protectedKey();
      fireEvent.keyDown(form, { key: "Escape" });
      fireEvent.click(action("取消选择"));
      expect(screen.queryByRole("dialog")).toBeNull();
      hoverTile(tile());
      for (const modifier of [
        { repeat: true },
        { isComposing: true },
        { keyCode: 229 },
        { shiftKey: true },
        { ctrlKey: true },
        { metaKey: true },
        { altKey: true },
      ]) {
        fireEvent.keyDown(document, { key: "Delete", ...modifier });
      }
      expect(trash).not.toHaveBeenCalled();
      expect(screen.queryByRole("dialog")).toBeNull();
      fireEvent.keyDown(document, { key: "Delete" });
      if (confirm) {
        const modal = within(
          screen.getByRole("dialog", { name: "移到回收站" }),
        );
        fireEvent.click(modal.getByRole("button", { name: "取消" }));
        expect(trash).not.toHaveBeenCalled();
      } else {
        await waitFor(() => expect(trash).toHaveBeenCalledTimes(1));
        expect(trash).toHaveBeenCalledWith({ editionId: 1 });
      }
    } finally {
      trash.mockRestore();
    }
  },
);

test("滚动和卡片移位后旧悬停目标不能触发回收", async () => {
  writeUiPref("edition.confirmDelete", "false");
  const { invoke, grid } = await library();
  const tile = grid.querySelector("#work-2")!;
  hoverTile(tile, grid.querySelector("#work-3")!);
  fireEvent.keyDown(document, { key: "Delete" });
  hoverTile(tile);
  scroll(grid, 30);
  fireEvent.keyDown(document, { key: "Delete" });
  expect(tile.isConnected).toBe(true);
  expect(invoke.mock.calls.some(([name]) => name === "edition_trash")).toBe(
    false,
  );
});

test("快捷评分保存中关闭浮层后不能重复提交同一作品", async () => {
  const mock = createLibraryMock(150, lifetime.signal);
  let finish: (() => void) | undefined;
  const invoke = vi.fn((name: string, payload: Parameters<typeof mock>[1]) => {
    if (name === "work_set_rating")
      return new Promise((resolve) => {
        finish = () => resolve(mock(name, payload));
      });
    return mock(name, payload);
  });
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  let grid = await screen.findByRole("listbox", { name: "封面墙" });
  await within(grid).findByText("サンプル作品 00002");
  const trigger = () =>
    within(grid.querySelector<HTMLElement>("#work-2")!).getByRole("button", {
      name: "快捷评分",
    });
  fireEvent.click(trigger());
  fireEvent.keyDown(screen.getByRole("button", { name: "1 颗心" }), {
    key: "End",
  });
  fireEvent.keyDown(document, { key: "Escape" });
  fireEvent.click(trigger());
  expect(screen.queryByRole("button", { name: "清除评分" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "主页" }));
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  grid = await screen.findByRole("listbox", { name: "封面墙" });
  await within(grid).findByText("サンプル作品 00002");
  fireEvent.click(trigger());
  expect(screen.queryByRole("button", { name: "清除评分" })).toBeNull();
  expect(
    invoke.mock.calls.filter(([name]) => name === "work_set_rating"),
  ).toHaveLength(1);
  await act(async () => finish?.());
  await waitFor(() => expect(trigger().textContent).toBe("10"));
  fireEvent.click(trigger());
  expect(screen.getByRole("button", { name: "清除评分" })).toBeTruthy();
});

function measureFirstRow() {
  let resizeTiles: (() => void) | undefined;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private resize: () => void) {}
      observe(node: Element) {
        if (node.classList.contains("tile-content")) resizeTiles = this.resize;
      }
      disconnect() {}
    },
  );
  return () => {
    const tile = document.querySelector("#work-2 .tile-content")!;
    vi.spyOn(
      tile.querySelector(".cover-image")!,
      "getBoundingClientRect",
    ).mockReturnValue(new DOMRect(0, 0, 178, 382));
    act(() => resizeTiles?.());
    expect(
      document.querySelector<HTMLElement>("#work-6")!.style.transform,
    ).toContain("400px");
  };
}

test("完整标题删除首行、中部和底部作品时保留上方已测高度，不写滚动条", async () => {
  writeUiPref("display.fullTitles", "true");
  writeUiPref("edition.confirmDelete", "false");
  const measure = measureFirstRow();
  const { grid } = await library();
  measure();
  scroll(grid, 1390);
  await within(grid).findByText("サンプル作品 00031");
  const writes = vi.fn();
  Object.defineProperty(grid, "scrollTop", {
    configurable: true,
    get: () => 1390,
    set: writes,
  });
  // 合成数据中第 26 项离线，即使关闭确认也不能移走。
  hoverTile(grid.querySelector("#work-26")!);
  fireEvent.keyDown(document, { key: "Delete" });
  for (const id of [31, 27, 21]) {
    const tile = grid.querySelector("#work-" + id)!;
    hoverTile(tile);
    fireEvent.keyDown(document, { key: "Delete" });
    await waitFor(() => expect(tile.isConnected).toBe(false));
    expect(
      grid.querySelector<HTMLElement>("#work-22")!.style.transform,
    ).toContain("1390px");
    expect(grid.querySelector("#work-26")).toBeTruthy();
    expect(writes).not.toHaveBeenCalled();
  }
});

test("退出阅读器只补取当前作品，等待回填时保留墙上原卡片", async () => {
  const { grid } = await library();
  const tile = grid.querySelector("#work-2")!;
  const title = within(grid).getByText("サンプル作品 00002");
  fireEvent.doubleClick(title);
  const viewer = within(await screen.findByRole("dialog", { name: "查看器" }));
  await viewer.findByRole("slider");
  const original = commands.libraryCards;
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  const fetch = vi
    .spyOn(commands, "libraryCards")
    .mockImplementation(async (args) => {
      await pending;
      return original(args);
    });
  try {
    fireEvent.click(viewer.getByRole("button", { name: "关闭" }));
    await waitFor(() => expect(fetch).toHaveBeenCalledWith({ ids: [2] }));
    expect(tile.contains(title)).toBe(true);
    expect(
      fetch.mock.calls.every(
        ([args]) => args.ids.length === 1 && args.ids[0] === 2,
      ),
    ).toBe(true);
    expect(grid.querySelector(".tile-skeleton")).toBeNull();
  } finally {
    release();
    fetch.mockRestore();
  }
});
test("返回时完整露出的卡片不因底部行距额外滚动", async () => {
  const { grid } = await library();
  const top = 7 * TILE_HEIGHT - 720 - 8;
  scroll(grid, top);
  fireEvent.doubleClick(await within(grid).findByText("サンプル作品 00031"));
  const viewer = within(await screen.findByRole("dialog", { name: "查看器" }));
  await viewer.findByRole("slider");
  fireEvent.click(viewer.getByRole("button", { name: "关闭" }));
  await within(grid).findByText("サンプル作品 00031");
  await act(
    () =>
      new Promise<void>((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
      ),
  );
  expect(grid.scrollTop).toBe(top);
});

test("关闭后用户先滚动则取消自动定位", async () => {
  const { grid } = await library();
  scroll(grid, 1320);
  fireEvent.doubleClick(await within(grid).findByText("サンプル作品 00031"));
  const viewer = within(await screen.findByRole("dialog", { name: "查看器" }));
  await viewer.findByRole("slider");
  fireEvent.click(viewer.getByRole("button", { name: "关闭" }));
  scroll(grid, 800);
  await within(grid).findByText("サンプル作品 00011");
  await act(
    () =>
      new Promise<void>((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
      ),
  );
  expect(grid.scrollTop).toBe(800);
});

test.each(["true", "false"] as const)(
  "阅读中刷新不漂移，退出完整露出末行，完整标题 %s",
  async (full) => {
    writeUiPref("display.fullTitles", full);
    const measure = full === "true" ? measureFirstRow() : undefined;
    const { grid, invoke } = await library();
    measure?.();
    const extra = measure ? 70 : 0;
    scroll(grid, 1320 + extra);
    const tile = (await within(grid).findByText("サンプル作品 00031")).closest(
      '[role="option"]',
    )!;
    fireEvent.doubleClick(tile);
    const viewer = within(
      await screen.findByRole("dialog", { name: "查看器" }),
    );
    await viewer.findByRole("slider");
    for (let i = 0; i < 2; i++) {
      const count = invoke.mock.calls.filter(
        ([name]) => name === "library_cards",
      ).length;
      await act(() =>
        emitMockEvent(EVENTS.libraryChanged, {
          added: [],
          removed: [],
          updated: [31],
          reset: false,
        }),
      );
      await waitFor(() =>
        expect(
          invoke.mock.calls.filter(([name]) => name === "library_cards").length,
        ).toBeGreaterThan(count),
      );
      expect(grid.scrollTop).toBe(1320 + extra);
    }
    fireEvent.click(viewer.getByRole("button", { name: "关闭" }));
    await waitFor(() =>
      expect(grid.scrollTop).toBe(7 * TILE_HEIGHT + extra - 720),
    );
  },
);

test("列表表头拖动及左右移动会持久化，隐藏和恢复列时表头与作品行同步", async () => {
  mockIPC(createLibraryMock(2, lifetime.signal), { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByRole("listbox", { name: "封面墙" });
  fireEvent.click(screen.getByRole("button", { name: "文字列表" }));
  const grid = within(screen.getByRole("grid", { name: "作品列表" }));
  const columns = () => grid.getAllByRole("columnheader");
  const [title, rating, pages, format] = columns();
  const dataTransfer = { setData: vi.fn() };
  fireEvent.dragStart(title, { dataTransfer });
  const dragOver = createEvent.dragOver(pages, { dataTransfer });
  Object.defineProperty(dragOver, "clientX", { value: 1 });
  fireEvent(pages, dragOver);
  expect(pages.getAttribute("data-list-insert")).toBe("after");
  const drop = createEvent.drop(pages, { dataTransfer });
  Object.defineProperty(drop, "clientX", { value: 1 });
  fireEvent(pages, drop);
  expect(columns().slice(0, 3)).toEqual([rating, pages, title]);
  expect(pages.hasAttribute("data-list-insert")).toBe(false);
  const preference = () =>
    JSON.parse(localStorage.getItem(samplePrefix + "listColumns") ?? "null");
  expect(preference().slice(0, 3)).toEqual(["rating", "page_count", "title"]);

  fireEvent.keyDown(title.querySelector("button")!, {
    key: "F10",
    shiftKey: true,
  });
  fireEvent.click(screen.getByRole("menuitem", { name: "左移" }));
  expect(preference().slice(0, 3)).toEqual(["rating", "title", "page_count"]);
  fireEvent.contextMenu(title);
  fireEvent.click(screen.getByRole("menuitem", { name: "右移" }));
  expect(columns().slice(0, 3)).toEqual([rating, pages, title]);
  expect(preference().slice(0, 3)).toEqual(["rating", "page_count", "title"]);

  const work = await grid.findByRole("button", { name: "サンプル作品 00001" });
  const row = within(work.closest<HTMLElement>('[role="row"]')!);
  expect(row.getAllByRole("gridcell")[2].contains(work)).toBe(true);
  fireEvent.contextMenu(format);
  const titleItem = screen.getByRole("menuitemcheckbox", { name: "标题" });
  expect(titleItem.getAttribute("aria-disabled")).toBe("true");
  fireEvent.click(titleItem);
  expect(columns()).toContain(title);
  fireEvent.click(
    screen.getByRole("menuitemcheckbox", { name: "格式", checked: true }),
  );
  expect(columns()).not.toContain(format);
  expect(preference()).not.toContain("format");
  expect(row.getAllByRole("gridcell")).toHaveLength(6);
  fireEvent.contextMenu(title);
  fireEvent.click(
    screen.getByRole("menuitemcheckbox", { name: "格式", checked: false }),
  );
  expect(preference().at(-1)).toBe("format");
  expect(columns().at(-1)?.textContent).toBe("格式");
  expect(row.getAllByRole("gridcell")).toHaveLength(7);
});

test.each([
  ["null", ["标题", "评分", "页数", "格式", "加入时间", "上次阅读", "状态"]],
  ["[4]", ["标题", "评分", "页数", "格式", "加入时间", "上次阅读", "状态"]],
  [
    '["title","title"]',
    ["标题", "评分", "页数", "格式", "加入时间", "上次阅读", "状态"],
  ],
  ['["format","unknown","rating"]', ["标题", "格式", "评分"]],
])("读取列表列偏好 %s 时复原合法可见列", async (raw, expected) => {
  localStorage.setItem(samplePrefix + "listColumns", raw);
  mockIPC(createLibraryMock(2, lifetime.signal), { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByRole("listbox", { name: "封面墙" });
  fireEvent.click(screen.getByRole("button", { name: "文字列表" }));
  expect(
    screen
      .getAllByRole("columnheader")
      .map((column) => column.textContent?.replace(/\s[↑↓]$/u, "")),
  ).toEqual(expected);
});

test("显示浮层切换固定密度，卡片宽度、键盘步长和可见封面随列数更新", async () => {
  let notifyResize: (() => void) | undefined;
  const observe = vi.fn();
  const disconnect = vi.fn();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(measure: () => void) {
        notifyResize = measure;
      }
      observe = observe;
      disconnect = disconnect;
    },
  );
  const mock = createLibraryMock(500, lifetime.signal);
  const viewports: ViewportArgs["editionIds"][] = [];
  mockIPC(
    (command, payload) => {
      if (command === "covers_set_viewport")
        viewports.push((payload as { args: ViewportArgs }).args.editionIds);
      return mock(command, payload);
    },
    { shouldMockEvents: true },
  );
  const { unmount } = render(<App preview={previewCover} />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  await within(grid).findByText("サンプル作品 00001");
  expect(observe).toHaveBeenCalledWith(grid);
  const tiles = () => within(grid).getAllByRole<HTMLElement>("option");
  expect(tiles()[0].style.width).toBe("180px");
  expect(tiles()[5].style.transform).toBe("translate(0px, 330px)");
  fireEvent.keyDown(grid, { key: "ArrowDown" });
  expect(grid.getAttribute("aria-activedescendant")).toBe("work-6");
  fireEvent.keyDown(grid, { key: "ArrowUp" });

  const display = screen.getByRole("button", { name: "更多" });
  for (const [columns, label] of [
    [5, "大（约 2×5）"],
    [6, "中（约 3×6）"],
    [8, "小（约 4×8）"],
  ] as const) {
    fireEvent.click(display);
    const panel = screen.getByRole("dialog", { name: "更多" });
    fireEvent.click(within(panel).getByRole("radio", { name: label }));
    fireEvent.keyDown(panel, { key: "Escape" });
    const width = (1024 - (columns - 1) * 16) / columns;
    expect(parseFloat(tiles()[0].style.width)).toBeCloseTo(width);
    const row = 330 + (width - 180) * (256 / 180);
    expect(tiles()[columns].style.transform).toBe(`translate(0px, ${row}px)`);
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    expect(grid.getAttribute("aria-activedescendant")).toBe(
      "work-" + (columns + 1),
    );
    fireEvent.keyDown(grid, { key: "ArrowUp" });
  }
  expect(localStorage.getItem(samplePrefix + "gridDensity")).toBe("8");

  const row = 330 + ((912 - 7 * 16) / 8 - 180) * (256 / 180);
  Object.defineProperties(grid, {
    clientWidth: { configurable: true, value: 912 },
    clientHeight: { configurable: true, value: 400 },
  });
  act(() => notifyResize?.());
  expect(tiles()[0].style.width).toBe("100px");
  scroll(grid, row * 3 + 1, 912, 400);
  await waitFor(() =>
    expect(viewports.at(-1)).toEqual(
      Array.from(
        { length: 8 * Math.ceil(401 / row) },
        (_, index) => 25 + index,
      ),
    ),
  );

  Object.defineProperty(grid, "clientHeight", {
    configurable: true,
    value: 200,
  });
  grid.scrollTop = 0;
  act(() => notifyResize?.());
  fireEvent.keyDown(grid, { key: "ArrowDown" });
  expect(grid.getAttribute("aria-activedescendant")).toBe("work-9");
  const revealedTop = grid.scrollTop;
  expect(revealedTop).toBeGreaterThanOrEqual(row);
  expect(revealedTop).toBeLessThanOrEqual(row * 2 - 200);
  fireEvent.keyDown(grid, { key: "ArrowRight" });
  expect(grid.getAttribute("aria-activedescendant")).toBe("work-10");
  expect(grid.scrollTop).toBe(revealedTop);

  unmount();
  expect(disconnect).toHaveBeenCalled();
});

test("显示浮层设为完整显示后，封面墙和详情都应用偏好", async () => {
  mockIPC(createLibraryMock(20, lifetime.signal), { shouldMockEvents: true });
  render(<App preview={previewCover} />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  await within(grid).findByText("サンプル作品 00001");
  expect(grid.querySelector(".cover-fit-crop img")).toBeTruthy();
  const display = screen.getByRole("button", { name: "更多" });
  fireEvent.click(display);
  const panel = screen.getByRole("dialog", { name: "更多" });
  const fit = within(panel).getByRole("radio", { name: "完整显示" });
  fireEvent.click(fit);
  fireEvent.keyDown(fit, { key: "Escape" });
  expect(localStorage.getItem(samplePrefix + "coverFit")).toBe("contain");
  expect(grid.querySelector(".cover-fit-contain img")).toBeTruthy();

  fireEvent.keyDown(grid, { key: "Enter" });
  const detail = await screen.findByRole("dialog", { name: "作品摘要" });
  const cover = await within(detail).findByRole("img", { name: /的封面$/ });
  expect(cover.closest(".cover-fit-contain")).toBeTruthy();
});

test("空白菜单刷新结果、切换标题和筛选栏、清除生效条件", async () => {
  const invoke = vi.fn(createLibraryMock(20, lifetime.signal));
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByText("サンプル作品 00001");
  function choose(name: string) {
    fireEvent.contextMenu(screen.getByRole("listbox", { name: "封面墙" }));
    fireEvent.click(screen.getByRole("menuitem", { name }));
  }
  invoke.mockClear();
  choose("刷新资料库");
  await waitFor(() =>
    expect(invoke.mock.calls.some(([name]) => name === "library_query")).toBe(
      true,
    ),
  );
  choose("显示完整标题");
  expect(localStorage.getItem(samplePrefix + "display.fullTitles")).toBe(
    "true",
  );
  choose("精简标题");
  choose("展开筛选栏");
  fireEvent.click(await screen.findByRole("button", { name: /^失效/ }));
  await waitFor(() =>
    expect(screen.queryByText("サンプル作品 00001")).toBeNull(),
  );
  choose("收起筛选栏");
  choose("清除全部筛选");
  await screen.findByText("サンプル作品 00001");
  expect(screen.queryByRole("button", { name: "删除全部" })).toBeNull();
});

test("空白右键切换失效文件和视图，行菜单确认后才移到回收站", async () => {
  const invoke = vi.fn(createLibraryMock(20, lifetime.signal));
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const missing = await screen.findByText("サンプル作品 00019");
  function blank() {
    fireEvent.contextMenu(
      document.querySelector(".library-page .virtual-space")!,
    );
    return within(screen.getByRole("menu", { name: "资料库快捷操作" }));
  }
  const menu = blank();
  expect(
    menu
      .getByRole("menuitem", {
        name: "清除全部筛选",
        description: "当前没有筛选条件",
      })
      .getAttribute("aria-disabled"),
  ).toBe("true");
  fireEvent.click(menu.getByRole("menuitem", { name: "隐藏失效文件" }));
  await waitFor(() => expect(missing.isConnected).toBe(false));
  expect(localStorage.getItem(samplePrefix + "hideMissing")).toBe("true");
  fireEvent.click(blank().getByRole("menuitem", { name: "显示失效文件" }));
  await screen.findByText("サンプル作品 00019");
  const title = "サンプル作品 00002";
  async function request() {
    fireEvent.contextMenu(await screen.findByText(title));
    expect(screen.queryByRole("menu", { name: "资料库快捷操作" })).toBeNull();
    fireEvent.click(screen.getByRole("menuitem", { name: "移到回收站" }));
    return within(screen.getByRole("dialog", { name: "移到回收站" }));
  }
  fireEvent.click((await request()).getByRole("button", { name: "取消" }));
  expect(invoke.mock.calls.some(([name]) => name === "edition_trash")).toBe(
    false,
  );
  fireEvent.click(blank().getByRole("menuitem", { name: "切换到文字列表" }));
  expect(blank().getByRole("menuitem", { name: "切换到封面墙" })).toBeTruthy();
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  fireEvent.click(
    (await request()).getByRole("button", { name: "移到回收站" }),
  );
  await screen.findByText("已移到回收站");
  expect(invoke).toHaveBeenCalledWith("edition_trash", {
    args: { editionId: 2 },
  });
  await waitFor(() => expect(screen.queryByText(title)).toBeNull());
});

test("回收站请求进行中禁止重复提交和取消，失败后仍能重试", async () => {
  const mock = createLibraryMock(2, lifetime.signal);
  let rejectTrash: (error: IpcError) => void = () => {};
  const pending = new Promise<never>((_, reject) => {
    rejectTrash = reject;
  });
  let first = true;
  const invoke = vi.fn((name: string, payload: Parameters<typeof mock>[1]) => {
    if (name === "edition_trash" && first) {
      first = false;
      return pending;
    }
    return mock(name, payload);
  });
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const title = "サンプル作品 00001";
  async function request() {
    fireEvent.contextMenu(await screen.findByText(title));
    fireEvent.click(screen.getByRole("menuitem", { name: "移到回收站" }));
    return screen.getByRole("dialog", { name: "移到回收站" });
  }
  const dialog = await request();
  const confirm = within(dialog).getByRole("button", { name: "移到回收站" });
  const cancel = within(dialog).getByRole("button", { name: "取消" });
  fireEvent.click(confirm);
  expect(confirm).toHaveProperty("disabled", true);
  expect(cancel).toHaveProperty("disabled", true);
  fireEvent.click(confirm);
  fireEvent.click(cancel);
  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  expect(dialog.isConnected).toBe(true);
  expect(
    invoke.mock.calls.filter(([name]) => name === "edition_trash"),
  ).toHaveLength(1);
  await act(() => {
    rejectTrash({
      code: "busy",
      message: "示例回收失败",
      detail: null,
      retryable: true,
    });
  });
  await screen.findByText("示例回收失败", { selector: ".toast span" });
  expect(dialog.isConnected).toBe(false);
  expect(screen.queryByText("已移到回收站")).toBeNull();
  fireEvent.click(
    within(await request()).getByRole("button", { name: "移到回收站" }),
  );
  await screen.findByText("已移到回收站");
  await waitFor(() => expect(screen.queryByText(title)).toBeNull());
});

test("无法读取的版本禁用回收但仍可定位文件", async () => {
  const mock = createLibraryMock(2, lifetime.signal);
  const invoke = vi.fn(
    async (name: string, payload: Parameters<typeof mock>[1]) => {
      const result = await mock(name, payload);
      if (name === "library_cards") {
        return (result as WorkCard[]).map((card) => ({
          ...card,
          status: "unreadable",
        }));
      }
      return result;
    },
  );
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  fireEvent.contextMenu(await screen.findByText("サンプル作品 00001"));
  const item = screen.getByRole("menuitem", {
    name: "移到回收站",
    description: "版本无法读取",
  });
  expect(item.getAttribute("aria-disabled")).toBe("true");
  fireEvent.click(item);
  expect(screen.queryByRole("dialog", { name: "移到回收站" })).toBeNull();
  expect(invoke.mock.calls.some(([name]) => name === "edition_trash")).toBe(
    false,
  );
  fireEvent.click(screen.getByRole("menuitem", { name: "文件" }));
  expect(
    screen
      .getByRole("menuitem", { name: "在资源管理器中显示" })
      .getAttribute("aria-disabled"),
  ).toBeNull();
});

test("隐藏失效只影响实际查询，可主动查看失效，清除后恢复隐藏", async () => {
  writeUiPref("hideMissing", "true");
  const mock = createLibraryMock(20, lifetime.signal);
  const queries: string[] = [];
  const facets: string[] = [];
  mockIPC(
    (name, payload) => {
      if (name === "library_query" || name === "library_facets")
        (name === "library_query" ? queries : facets).push(
          (payload as { args: LibraryQuery }).args.status,
        );
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByText("サンプル作品 00001");
  expect(queries.at(-1)).toBe("ok");
  expect(screen.queryByRole("button", { name: "删除全部" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  await waitFor(() => expect(facets).toContain("ok"));
  fireEvent.click(screen.getByRole("button", { name: /^失效/ }));
  await screen.findByText("サンプル作品 00019");
  expect(queries.at(-1)).toBe("missing");
  fireEvent.click(screen.getByRole("button", { name: "删除全部" }));
  await waitFor(() => expect(queries.at(-1)).toBe("ok"));
});
test("评分下限支持半颗心 7 分、整颗心 8 分、键盘 7 分、快捷项与取消", async () => {
  const mock = createLibraryMock(20, lifetime.signal);
  const limits: LibraryQuery["ratingMin"][] = [];
  mockIPC(
    (command, payload) => {
      if (command === "library_query") {
        limits.push((payload as { args: LibraryQuery }).args.ratingMin);
      }
      return mock(command, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByRole("listbox", { name: "封面墙" });
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  const trigger = screen.getByRole("button", { name: /^评分下限/ });
  const panel = () => screen.getByRole("dialog", { name: "评分下限" });
  const slider = () =>
    within(panel()).getByRole("slider", { name: "最低评分" });
  const open = async () => {
    fireEvent.click(trigger);
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    // 焦点在面板挂载后的下一帧移入，机器忙时会晚一点。
    await waitFor(() => expect(document.activeElement).toBe(slider()));
  };
  const closed = () => {
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("dialog", { name: "评分下限" })).toBeNull();
  };

  expect(trigger.getAttribute("aria-haspopup")).toBe("dialog");
  expect(trigger.textContent).toContain("评分不限");
  await open();
  const fourth = slider().children[3];
  vi.spyOn(fourth, "getBoundingClientRect").mockReturnValue(
    new DOMRect(10, 0, 40, 36),
  );
  fireEvent.mouseMove(fourth, { clientX: 20 });
  expect(panel().querySelector("output")?.textContent).toBe("≥ 7");
  expect(fourth.querySelector("clipPath rect")?.getAttribute("width")).toBe(
    "12",
  );
  fireEvent.mouseMove(fourth, { clientX: 40 });
  expect(panel().querySelector("output")?.textContent).toBe("≥ 8");
  fireEvent.mouseLeave(fourth);
  expect(panel().querySelector("output")?.textContent).toBe("评分不限");
  fireEvent.mouseMove(fourth, { clientX: 20 });
  expect(limits.at(-1)).toBeNull();
  const beforeConfirm = limits.length;
  fireEvent.click(fourth, { clientX: 20 });
  fireEvent.click(fourth, { clientX: 40 });
  await waitFor(() => expect(limits.at(-1)).toBe(7));
  await waitFor(closed);
  expect(limits.slice(beforeConfirm)).toEqual([7]);
  expect(document.activeElement).toBe(trigger);

  await open();
  const whole = slider().children[3];
  vi.spyOn(whole, "getBoundingClientRect").mockReturnValue(
    new DOMRect(10, 0, 40, 36),
  );
  fireEvent.click(whole, { clientX: 40 });
  await waitFor(() => expect(limits.at(-1)).toBe(8));
  await waitFor(closed);
  await open();
  fireEvent.keyDown(slider(), { key: "ArrowLeft" });
  expect(slider().getAttribute("aria-valuenow")).toBe("7");
  fireEvent.keyDown(slider(), { key: "ArrowRight" });
  expect(slider().getAttribute("aria-valuenow")).toBe("8");
  fireEvent.keyDown(slider(), { key: "ArrowLeft" });
  fireEvent.keyDown(slider(), { key: "Enter" });
  await waitFor(() => expect(limits.at(-1)).toBe(7));
  closed();
  expect(trigger.textContent).toContain("≥ 7");

  await open();
  fireEvent.keyDown(slider(), { key: "ArrowRight" });
  fireEvent.keyDown(slider(), { key: "Escape" });
  closed();
  expect(limits.at(-1)).toBe(7);

  await open();
  fireEvent.click(screen.getByRole("combobox", { name: "搜索作品" }));
  closed();
  expect(limits.at(-1)).toBe(7);
  for (const next of [6, 7, 8, 9, null]) {
    await open();
    fireEvent.click(
      within(panel()).getByRole("button", {
        name: new RegExp(next === null ? "^不限" : `^≥ ${next}(?: ·|$)`),
      }),
    );
    await waitFor(() => expect(limits.at(-1)).toBe(next));
    closed();
  }
});

test("2.5 万项宽屏滚动时封面节点少于 300，只取新窗口内未缓存的卡片", async () => {
  const mock = createLibraryMock(25_000, lifetime.signal);
  const cards: CardsArgs["ids"][] = [];
  const viewports: ViewportArgs["editionIds"][] = [];
  mockIPC(
    (command, payload) => {
      if (command === "library_cards")
        cards.push((payload as { args: CardsArgs }).args.ids);
      if (command === "covers_set_viewport")
        viewports.push((payload as { args: ViewportArgs }).args.editionIds);
      return mock(command, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App preview={previewCover} />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  expect(await within(grid).findByText("サンプル作品 00001")).toBeTruthy();
  expect(grid.querySelectorAll(".cover-tile").length).toBeLessThan(300);
  const initialIds = cards.flat();
  cards.length = 0;

  // 模拟 4K 客户区，滚动后的窗口需要取超过一批。
  const firstVisible = 19 * 100 + 1;
  scroll(grid, TILE_HEIGHT * 100, 3840, 2160);
  await waitFor(() =>
    expect(within(grid).queryByText("サンプル作品 01901")).toBeTruthy(),
  );
  expect(within(grid).queryByText("サンプル作品 00001")).toBeNull();
  expect(grid.querySelectorAll(".cover-tile").length).toBeLessThan(300);
  expect(grid.querySelectorAll("img").length).toBeLessThan(300);
  expect(cards.map((batch) => batch.length)).toEqual([200, 85]);
  const requested = cards.flat();
  expect(new Set(requested).size).toBe(requested.length);
  expect(requested.every((id) => !initialIds.includes(id))).toBe(true);
  expect(requested).toEqual(
    [...grid.querySelectorAll(".cover-tile")].map((node) =>
      Number(node.id.slice(5)),
    ),
  );
  await waitFor(() =>
    expect(viewports.at(-1)).toEqual(
      Array.from({ length: 19 * 7 }, (_, index) => index + firstVisible),
    ),
  );

  // 回到顶部时不再次请求已缓存的首屏范围。
  cards.length = 0;
  scroll(grid, 0);
  expect(await within(grid).findByText("サンプル作品 00001")).toBeTruthy();
  expect(cards).toHaveLength(0);

  // 超宽窗口内仍渲染完整可见行，封面节点数低于上限。
  scroll(grid, TILE_HEIGHT * 200, 7680, 4320);
  await within(grid).findByText("サンプル作品 03801");
  expect(grid.querySelectorAll(".cover-tile")).toHaveLength(285);
  expect(grid.querySelectorAll("img").length).toBeLessThan(300);
});

test("键盘移动至后续行并滚入视口，Enter 打开当前作品", async () => {
  mockIPC(createLibraryMock(100, lifetime.signal), { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  await within(grid).findByText("サンプル作品 00001");
  scroll(grid, 0, 400, TILE_HEIGHT * 2);
  await waitFor(() =>
    expect(within(grid).getAllByRole("option")).toHaveLength(8),
  );

  fireEvent.keyDown(grid, { key: "ArrowDown" });
  fireEvent.keyDown(grid, { key: "ArrowDown" });
  expect(grid.scrollTop).toBe(TILE_HEIGHT);
  expect(grid.getAttribute("aria-activedescendant")).toBe("work-5");
  fireEvent.keyDown(grid, { key: "Enter" });
  const dialog = screen.getByRole("dialog", { name: "作品摘要" });
  expect(
    await within(dialog).findByRole("heading", { name: "サンプル作品 00005" }),
  ).toBeTruthy();
});

test("文字列表虚拟化，列标题排序，搜索防抖后重置滚动", async () => {
  const mock = createLibraryMock(500, lifetime.signal);
  const queries: LibraryQuery[] = [];
  mockIPC(
    (name, payload) => {
      if (name === "library_query")
        queries.push((payload as { args: LibraryQuery }).args);
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByRole("listbox", { name: "封面墙" });
  fireEvent.click(screen.getByRole("button", { name: "文字列表" }));
  const table = screen.getByRole("grid", { name: "作品列表" });
  expect(within(table).getAllByRole("columnheader")).toHaveLength(7);
  const scroller = within(table).getByRole("rowgroup");
  scroll(scroller, 5000, 1024, 520);
  await waitFor(() =>
    expect(within(table).queryByText("サンプル作品 00001")).toBeNull(),
  );
  expect(within(table).getAllByRole("row").length).toBeLessThan(50);
  await waitFor(() =>
    expect(table.querySelector(".row-book img")?.getAttribute("loading")).toBe(
      "lazy",
    ),
  );

  fireEvent.click(within(table).getByRole("button", { name: "页数" }));
  await waitFor(() =>
    expect(queries.at(-1)).toMatchObject({
      sort: "page_count",
      descending: false,
    }),
  );
  expect(scroller.scrollTop).toBe(0);
  scroll(scroller, 2000, 1024, 520);
  const search = screen.getByRole("combobox", { name: "搜索作品" });
  fireEvent.change(search, { target: { value: "00" } });
  fireEvent.change(search, { target: { value: "00155" } });
  expect(queries.at(-1)?.text).toBeNull();
  await waitFor(() => expect(queries.at(-1)?.text).toBe("00155"));
  expect(queries.some((query) => query.text === "00")).toBe(false);
  expect(scroller.scrollTop).toBe(0);
  expect(await within(table).findByText("サンプル作品 00155")).toBeTruthy();
});

test("普通变更只使对应卡片失效，reset 清空窗口缓存并保持滚动位置", async () => {
  const mock = createLibraryMock(200, lifetime.signal);
  let title = "";
  let queries = 0;
  let omitted = 0;
  const batches: CardsArgs["ids"][] = [];
  mockIPC(
    (name, payload) => {
      if (name === "library_query") {
        queries += 1;
        const result = mock(name, payload) as LibraryQueryResult;
        return {
          ids: result.ids.slice(omitted),
          total: result.total - omitted,
        };
      }
      if (name === "library_cards") {
        batches.push((payload as { args: CardsArgs }).args.ids);
        return (mock(name, payload) as WorkCard[]).map((card) =>
          card.id === 1 && title ? { ...card, title } : card,
        );
      }
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  await within(grid).findByText("サンプル作品 00001");
  title = "修改后的示例标题";
  batches.length = 0;
  await act(() =>
    emitMockEvent(EVENTS.libraryChanged, {
      added: [],
      updated: [1],
      removed: [],
      reset: false,
    }),
  );
  expect(await within(grid).findByText(title)).toBeTruthy();
  expect(batches).toEqual([[1]]);

  scroll(grid, TILE_HEIGHT * 10);
  await within(grid).findByText("サンプル作品 00051");
  batches.length = 0;
  const previousQueries = queries;
  omitted = 5;
  await act(() =>
    emitMockEvent(EVENTS.libraryChanged, {
      added: [],
      updated: [],
      removed: [],
      reset: true,
    }),
  );
  await waitFor(() => expect(batches.flat()).toContain(51));
  expect(queries).toBe(previousQueries + 1);
  expect(grid.scrollTop).toBe(TILE_HEIGHT * 9);
  expect(within(grid).queryByText(title)).toBeNull();
});

test("后台变更合并补查，改排序立即查询并使用最新结果", async () => {
  vi.useFakeTimers();
  const mock = createLibraryMock(20, lifetime.signal);
  const queries: LibraryQuery[] = [];
  let latest = 1;
  let active = 0;
  let maxActive = 0;
  mockIPC(
    (name, payload) => {
      if (name !== "library_query") return mock(name, payload);
      queries.push((payload as { args: LibraryQuery }).args);
      maxActive = Math.max(maxActive, ++active);
      const ids = [latest];
      return new Promise<LibraryQueryResult>((resolve) =>
        setTimeout(() => {
          active -= 1;
          resolve({ ids, total: ids.length });
        }, 100),
      );
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await act(() => vi.advanceTimersByTimeAsync(100));
  expect(screen.getByText("サンプル作品 00001")).toBeTruthy();
  queries.length = 0;
  for (let change = 2; change <= 11; change += 1) {
    latest = change;
    await act(() =>
      emitMockEvent(EVENTS.libraryChanged, {
        added: [],
        updated: [change],
        removed: [],
        reset: false,
      }),
    );
    if (change === 5) {
      fireEvent.click(screen.getByRole("button", { name: "文字列表" }));
      fireEvent.click(screen.getByRole("button", { name: "标题" }));
    }
    await act(() => vi.advanceTimersByTimeAsync(10));
  }
  await act(() => vi.advanceTimersByTimeAsync(200));
  expect(queries).toHaveLength(3);
  expect(queries.slice(1).map((q) => q.sort)).toEqual(["title", "title"]);
  expect(maxActive).toBe(2);
  expect(screen.getByText("サンプル作品 00011")).toBeTruthy();
});

test("卡片批量请求尚未返回时双击仍可直接打开查看器", async () => {
  const mock = createLibraryMock(3, lifetime.signal);
  mockIPC(
    (name, payload) =>
      name === "library_cards" ? new Promise(() => {}) : mock(name, payload),
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const grid = within(await screen.findByRole("listbox", { name: "封面墙" }));
  const [tile] = await grid.findAllByRole("option");
  expect(within(tile).getByLabelText("正在读取卡片")).toBeTruthy();
  fireEvent.click(tile, { detail: 1 });
  fireEvent.click(tile, { detail: 2 });
  fireEvent.doubleClick(tile);
  const viewer = within(await screen.findByRole("dialog", { name: "查看器" }));
  expect(await viewer.findByRole("slider")).toHaveProperty("value", "1");
  expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
});

test("单击稍候打开详情，快速双击详情不闪，慢一点按在详情上仍按双击打开查看器", async () => {
  const mock = createLibraryMock(3, lifetime.signal);
  mockIPC(mock, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const grid = within(await screen.findByRole("listbox", { name: "封面墙" }));
  const [tile] = await grid.findAllByRole("option");
  fireEvent.click(tile, { detail: 1 });
  // 等待双击的 200 ms 内详情还没出现，快速双击时不会闪一下。
  expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
  const detail = await screen.findByRole("dialog", { name: "作品摘要" });
  fireEvent.mouseDown(detail, { button: 0 });
  fireEvent.mouseUp(document.body, { button: 0 });
  const viewer = within(await screen.findByRole("dialog", { name: "查看器" }));
  expect(await viewer.findByRole("slider")).toHaveProperty("value", "1");
  expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
});

test.each(["封面墙", "文字列表"] as const)(
  "%s 右键不改变高亮、选中或详情，快捷键可重新打开菜单并执行三个操作",
  async (view) => {
    const mock = createLibraryMock(3, lifetime.signal);
    const invoke = vi.fn(mock);
    mockIPC(invoke, { shouldMockEvents: true });
    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "资料库" }));
    if (view === "文字列表")
      fireEvent.click(screen.getByRole("button", { name: view }));

    const title = await screen.findByText("サンプル作品 00002");
    const item = title.closest<HTMLElement>(
      view === "封面墙" ? '[role="option"]' : '[role="row"]',
    )!;
    const viewport = item.closest<HTMLElement>(".virtual-scroll")!;
    const menu = () => within(screen.getByRole("menu", { name: "作品操作" }));
    const action = (name: string) => menu().getByRole("menuitem", { name });

    const attr = view === "封面墙" ? "data-active" : "aria-current";
    const state = () =>
      Array.from(viewport.querySelectorAll("[aria-selected]"), (node) => [
        node.getAttribute(attr),
        node.getAttribute("aria-selected"),
      ]);
    const before = state();
    fireEvent.mouseDown(item, { button: 2 });
    fireEvent.contextMenu(item, { clientX: 120, clientY: 140 });
    expect(state()).toEqual(before);
    expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
    expect(document.activeElement).toBe(action("作品详情"));
    fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
    expect(document.activeElement).toBe(action("移到回收站"));
    fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
    expect(document.activeElement).toBe(action("文件"));
    fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
    expect(document.activeElement).toBe(
      screen.getByRole("menuitem", { name: "在资源管理器中显示" }),
    );
    fireEvent.keyDown(document.activeElement!, { key: "Enter" });
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("edition_reveal", {
        args: { editionId: 2 },
      }),
    );
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(viewport);

    fireEvent.keyDown(viewport, {
      key: view === "封面墙" ? "ArrowRight" : "ArrowDown",
    });
    fireEvent.keyDown(viewport, { key: "F10", shiftKey: true });
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(action("阅读"));
    fireEvent.keyDown(document.activeElement!, { key: "Enter" });
    const viewer = await screen.findByRole("dialog", { name: "查看器" });
    await within(viewer).findByRole("slider");
    expect(invoke).toHaveBeenCalledWith("edition_open", {
      args: { editionId: 2 },
    });
    fireEvent.click(within(viewer).getByRole("button", { name: "关闭" }));
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "查看器" })).toBeNull(),
    );

    fireEvent.keyDown(viewport, { key: "ContextMenu" });
    fireEvent.click(action("作品详情"));
    const detail = await screen.findByRole("region", { name: "作品详情" });
    expect(await within(detail).findByText("サンプル作品 00002")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("work_get", { args: { workId: 2 } });
  },
);

test("列表视口尚未更新时，快捷键使用实际获得焦点的缓冲行", async () => {
  const invoke = vi.fn(createLibraryMock(20, lifetime.signal));
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  fireEvent.click(screen.getByRole("button", { name: "文字列表" }));
  // 默认视口为 720px，只覆盖前 14 行，缓冲区已渲染第 15 行。
  const title = await screen.findByRole("button", {
    name: "サンプル作品 00015",
  });
  act(() => title.focus());
  fireEvent.keyDown(title, { key: "F10", shiftKey: true });
  fireEvent.click(screen.getByRole("menuitem", { name: "作品详情" }));
  expect(invoke).toHaveBeenCalledWith("work_get", { args: { workId: 15 } });
});

test("离线和失效的主版本禁用定位并显示原因", async () => {
  const mock = createLibraryMock(20, lifetime.signal);
  const invoke = vi.fn(mock);
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));

  for (const [title, reason] of [
    ["サンプル作品 00013", "资料库离线"],
    ["サンプル作品 00019", "文件已失效"],
  ]) {
    const tile = (await screen.findByText(title)).closest('[role="option"]')!;
    fireEvent.contextMenu(tile);
    expect(
      screen
        .getByRole("menuitem", { name: "移到回收站", description: reason })
        .getAttribute("aria-disabled"),
    ).toBe("true");
    fireEvent.click(screen.getByRole("menuitem", { name: "文件" }));
    const menu = within(screen.getByRole("menu", { name: "文件" }));
    const reveal = menu.getByRole("menuitem", {
      name: "在资源管理器中显示",
      description: reason,
    });
    expect(reveal.getAttribute("aria-disabled")).toBe("true");
    expect(within(reveal).getByText(reason)).toBeTruthy();
    fireEvent.click(reveal);
    fireEvent.keyDown(document.activeElement!, { key: "End" });
    fireEvent.keyDown(reveal, { key: "Enter" });
    expect(screen.getAllByRole("menu")).toHaveLength(2);
    fireEvent.keyDown(reveal, { key: "Escape" });
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
  }
  expect(
    invoke.mock.calls.some(([command]) => command === "edition_reveal"),
  ).toBe(false);
});

test("菜单贴齐窗口边缘并在点击外部、滚动或窗口失焦时关闭", async () => {
  const measure = HTMLElement.prototype.getBoundingClientRect;
  const spy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect");
  spy.mockImplementation(function (this: HTMLElement) {
    return this.getAttribute("role") === "menu"
      ? new DOMRect(0, 0, 240, 110)
      : measure.call(this);
  });
  try {
    mockIPC(createLibraryMock(3, lifetime.signal), { shouldMockEvents: true });
    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "资料库" }));
    const grid = await screen.findByRole("listbox");
    const tile = (await within(grid).findAllByRole("option"))[0];
    const open = () =>
      fireEvent.contextMenu(tile, {
        clientX: window.innerWidth - 1,
        clientY: window.innerHeight - 1,
      });
    open();
    const menu = screen.getByRole("menu");
    expect(menu.style.left).toBe(window.innerWidth - 240 + "px");
    expect(menu.style.top).toBe(window.innerHeight - 110 + "px");
    fireEvent.click(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
    open();
    fireEvent.scroll(grid);
    expect(screen.queryByRole("menu")).toBeNull();
    open();
    fireEvent.blur(window);
    expect(screen.queryByRole("menu")).toBeNull();
  } finally {
    spy.mockRestore();
  }
});

test("封面双击直接打开，原地重开时等待关闭进度写完", async () => {
  const mock = createLibraryMock(100, lifetime.signal);
  let opens = 0;
  let finishSave: (() => void) | undefined;
  mockIPC(
    (name, payload) => {
      if (name === "edition_open") opens += 1;
      if (name === "progress_set") {
        return new Promise((resolve) => {
          finishSave = () => resolve(mock(name, payload));
        });
      }
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  scroll(grid, TILE_HEIGHT * 4);
  async function doubleClick() {
    const tile = (await within(grid).findByText("サンプル作品 00021")).closest(
      '[role="option"]',
    )!;
    fireEvent.click(tile, { detail: 1 });
    fireEvent.click(tile, { detail: 2 });
    fireEvent.doubleClick(tile);
  }
  await doubleClick();
  let viewer = within(await screen.findByRole("dialog", { name: "查看器" }));
  expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
  await viewer.findByRole("slider");
  fireEvent.click(viewer.getByRole("button", { name: "下一页" }));
  fireEvent.keyDown(viewer.getByRole("button", { name: "关闭" }), {
    key: "Escape",
  });
  expect(grid.scrollTop).toBe(TILE_HEIGHT * 4);
  expect(document.activeElement).toBe(grid);
  await doubleClick();
  viewer = within(await screen.findByRole("dialog", { name: "查看器" }));
  expect(opens).toBe(1);
  expect(viewer.queryByRole("slider")).toBeNull();
  expect(finishSave).toBeDefined();
  await act(async () => finishSave?.());
  expect(await viewer.findByRole("slider")).toHaveProperty("value", "2");
  expect(opens).toBe(2);
});

test("thumb:ready 只重试当前失败的封面并使用事件中的修订号", async () => {
  mockIPC(createLibraryMock(3, lifetime.signal), { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  const first = (await within(grid).findByText("サンプル作品 00001")).closest(
    ".cover-tile",
  )!;
  const second = within(grid)
    .getByText("サンプル作品 00002")
    .closest(".cover-tile")!;
  const previous = first.querySelector("img")!;
  const unaffected = second.querySelector("img")!;
  expect(previous.getAttribute("loading")).toBe("lazy");
  expect(previous.getAttribute("decoding")).toBe("async");

  fireEvent.error(previous);
  expect(
    await within(first as HTMLElement).findByLabelText("封面暂不可用"),
  ).toBeTruthy();
  await act(() =>
    emitMockEvent(EVENTS.thumbReady, {
      items: [
        { editionId: 1, rev: "2a" },
        { editionId: 2, rev: "2b" },
        { editionId: 10, rev: "aa" },
      ],
    }),
  );
  expect(first.querySelector("img")?.src).toMatch(
    new RegExp("/cover/1\\?v=2a" + sampleQuery + "$", "u"),
  );
  expect(second.querySelector("img")).toBe(unaffected);
  expect(unaffected.src).toMatch(
    new RegExp("/cover/2\\?v=1" + sampleQuery + "$", "u"),
  );

  fireEvent.click(screen.getByRole("button", { name: "文字列表" }));
  const listCover = document.querySelector("#work-3 img")!;
  fireEvent.error(listCover);
  await act(() =>
    emitMockEvent(EVENTS.thumbReady, { items: [{ editionId: 3, rev: "3c" }] }),
  );
  expect(document.querySelector<HTMLImageElement>("#work-3 img")?.src).toMatch(
    new RegExp("/cover/3\\?v=3c" + sampleQuery + "$", "u"),
  );
  fireEvent.click(screen.getByRole("button", { name: "封面墙" }));
  const remounted = screen.getByRole("listbox", { name: "封面墙" });
  expect(remounted.querySelector("#work-1 img")).toHaveProperty(
    "src",
    expect.stringMatching(
      new RegExp("/cover/1\\?v=2a" + sampleQuery + "$", "u"),
    ),
  );
  expect(remounted.querySelector("#work-3 img")).toHaveProperty(
    "src",
    expect.stringMatching(
      new RegExp("/cover/3\\?v=3c" + sampleQuery + "$", "u"),
    ),
  );
});

test("手动滚动后选中项、键盘焦点与回车打开的作品一致", async () => {
  mockIPC(createLibraryMock(100, lifetime.signal), { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  await within(grid).findByText("サンプル作品 00001");
  scroll(grid, TILE_HEIGHT * 2, 400, TILE_HEIGHT * 2);
  await waitFor(() =>
    expect(grid.querySelectorAll(".cover-tile")).toHaveLength(12),
  );
  expect(grid.getAttribute("aria-activedescendant")).toBe("work-5");
  expect(grid.querySelector('[data-active="true"]')?.id).toBe("work-5");
  fireEvent.keyDown(grid, { key: "Enter" });
  const drawer = screen.getByRole("dialog", { name: "作品摘要" });
  expect(
    await within(drawer).findByRole("heading", { name: "サンプル作品 00005" }),
  ).toBeTruthy();
});

test("筛选失败后收起旧结果，重试使用当前筛选", async () => {
  const mock = createLibraryMock(20, lifetime.signal);
  let failQuery = false;
  mockIPC(
    (name, payload) => {
      if (name === "library_query" && failQuery)
        throw {
          code: "busy",
          message: "示例查询繁忙",
          detail: null,
          retryable: true,
        } satisfies IpcError;
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByText("サンプル作品 00001");
  failQuery = true;
  fireEvent.click(screen.getByRole("button", { name: "筛选" }));
  fireEvent.click(screen.getByRole("button", { name: /^失效/ }));
  await screen.findByText("示例查询繁忙", { selector: ".toast span" });
  expect(screen.queryByRole("listbox", { name: "封面墙" })).toBeNull();
  failQuery = false;
  fireEvent.click(screen.getByRole("button", { name: "重试" }));
  await screen.findByText("サンプル作品 00019");
  expect(screen.queryByText("サンプル作品 00001")).toBeNull();
});

test("默认不查词，打开后封面墙批量注音，列表、详情和阅读器复用结果", async () => {
  mockIPC(createLibraryMock(6, lifetime.signal), { shouldMockEvents: true });
  const lookup = vi.spyOn(commands, "textGloss");
  try {
    render(<App preview={previewCover} />);
    fireEvent.click(screen.getByRole("button", { name: "资料库" }));
    const wall = await screen.findByRole("listbox", { name: "封面墙" });
    await within(wall).findByText("サンプル作品 00006");
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 40));
    });
    expect(lookup).not.toHaveBeenCalled();
    expect(wall.querySelector(".title-gloss")).toBeNull();
    act(() => writeUiPref("display.katakanaGloss", "true"));
    // 批次发出前关闭，已卸载的标题不再请求。
    act(() => writeUiPref("display.katakanaGloss", "false"));
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 40));
    });
    expect(lookup).not.toHaveBeenCalled();
    act(() => writeUiPref("display.katakanaGloss", "true"));
    const check = (selector: string) =>
      waitFor(() =>
        expect(
          document.querySelector(selector + " .title-gloss > .gloss-note")
            ?.textContent,
          selector,
        ).toBe("sample"),
      );
    await check(".tile-title");
    expect(wall.querySelector(".title-gloss")?.firstChild?.textContent).toBe(
      "サンプル",
    );
    expect(lookup).toHaveBeenCalledTimes(1);
    expect(lookup.mock.calls[0][0].texts).toHaveLength(6);
    fireEvent.click(screen.getByRole("button", { name: "文字列表" }));
    await check(".row-title");
    fireEvent.keyDown(screen.getByRole("rowgroup"), { key: "Enter" });
    await check(".detail-overview h3");
    const detail = screen.getByRole("dialog", { name: "作品摘要" });
    fireEvent.click(within(detail).getByRole("button", { name: "阅读" }));
    await check(".viewer-toolbar h2");
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 40));
    });
    expect(lookup).toHaveBeenCalledTimes(1);
    const text = lookup.mock.calls[0][0].texts[0];
    lookup.mockResolvedValueOnce([[{ text, gloss: "updated" }]]);
    await act(async () => {
      await emitMockEvent(EVENTS.glossUpdated, {
        texts: [text, "未显示的合成タイトル"],
      });
    });
    await waitFor(() =>
      expect(screen.getAllByText("updated").length).toBeGreaterThan(0),
    );
    expect(lookup).toHaveBeenCalledTimes(2);
    expect(lookup).toHaveBeenLastCalledWith({ texts: [text] });
  } finally {
    lookup.mockRestore();
  }
});

test("侧键只在按下时关闭最上层或切换历史，阅读器松开不重复返回", async () => {
  mockIPC(createLibraryMock(8, lifetime.signal), { shouldMockEvents: true });
  render(<App preview={previewCover} />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  function side(button: number) {
    for (const type of ["mousedown", "mouseup", "auxclick"]) {
      const event = new MouseEvent(type, {
        button,
        bubbles: true,
        cancelable: true,
      });
      fireEvent(window, event);
      expect(event.defaultPrevented).toBe(true);
    }
  }
  const settings = screen.getByRole("button", { name: "设置" });
  fireEvent.click(settings);
  side(3);
  const wall = () => screen.getByRole("listbox", { name: "封面墙" });
  await screen.findByRole("listbox", { name: "封面墙" });
  side(4);
  expect(settings.getAttribute("aria-current")).toBe("page");
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByText("サンプル作品 00001");
  fireEvent.click(screen.getByRole("button", { name: "更多" }));
  side(3);
  expect(screen.queryByRole("dialog", { name: "更多" })).toBeNull();
  fireEvent.contextMenu(within(wall()).getAllByRole("option")[0]);
  screen.getByRole("menu");
  side(3);
  expect(screen.queryByRole("menu")).toBeNull();
  fireEvent.keyDown(wall(), { key: "Enter" });
  await screen.findByRole("dialog", { name: "作品摘要" });
  side(3);
  expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
  fireEvent.doubleClick(within(wall()).getAllByRole("option")[0]);
  await screen.findByRole("dialog", { name: "查看器" });
  side(4);
  screen.getByRole("dialog", { name: "查看器" });
  side(3);
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "查看器" })).toBeNull(),
  );
  wall();
  side(3);
  expect(settings.getAttribute("aria-current")).toBe("page");
});

test("完整标题同步虚拟高度、行数和悬停全文，关闭恢复默认", async () => {
  let resizeTiles: (() => void) | undefined;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      resize: () => void;
      constructor(resize: () => void) {
        this.resize = resize;
      }
      observe(node: Element) {
        if (node.classList.contains("tile-content")) resizeTiles = this.resize;
      }
      disconnect() {}
    },
  );
  const title = "[作者] " + "合成标题・長いタイトル".repeat(30);
  const mock = createLibraryMock(20, lifetime.signal);
  mockIPC(
    (name, payload) => {
      if (name === "library_cards")
        return (mock(name, payload) as WorkCard[]).map((card) =>
          card.id === 1 ? { ...card, title } : card,
        );
      return mock(name, payload);
    },
    { shouldMockEvents: true },
  );
  render(<App preview={previewCover} />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByText(title);
  const toggle = (on: boolean) =>
    act(() => writeUiPref("display.fullTitles", on ? "true" : "false"));
  const space = () =>
    document.querySelector<HTMLElement>(".virtual-space")!.style.height;
  const check = (selector: string, full: boolean) => {
    expect(document.querySelector(selector)?.getAttribute("title")).toBe(title);
    expect(
      document.querySelector(".library-page")?.getAttribute("data-full-titles"),
    ).toBe(String(full));
  };
  const initial = space();
  toggle(true);
  check(".tile-title", true);
  expect(document.querySelector<HTMLElement>(".cover-tile")!.style.height).toBe(
    "314px",
  );
  expect(space()).toBe(initial);
  const secondLine = () =>
    document.querySelectorAll<HTMLElement>(".cover-tile")[5].style.transform;
  expect(secondLine()).toBe("translate(0px, 330px)");
  const contents = document.querySelectorAll<HTMLElement>(".tile-content");
  contents.forEach((node, index) => {
    vi.spyOn(
      node.querySelector(".cover-image")!,
      "getBoundingClientRect",
    ).mockReturnValue(new DOMRect(0, 0, 178, index === 1 ? 350 : 290));
  });
  act(() => resizeTiles?.());
  expect(contents[0].parentElement?.style.height).toBe("352px");
  expect(contents[1].parentElement?.style.height).toBe("352px");
  expect(contents[5].parentElement?.style.height).toBe("292px");
  for (let i = 0; i < 5; i++) {
    act(() => resizeTiles?.());
    expect(secondLine()).toBe("translate(0px, 368px)");
  }
  for (const value of ["true", "false"] as const) {
    act(() => writeUiPref("display.titleOnly", value));
    expect(document.querySelector(".tile-title")?.textContent).toBe(
      value === "true" ? title.slice(5) : title,
    );
    check(".tile-title", true);
    expect(secondLine()).toBe("translate(0px, 330px)");
    act(() => resizeTiles?.());
    expect(secondLine()).toBe("translate(0px, 368px)");
  }
  fireEvent.click(screen.getByRole("button", { name: "设置" }));
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByText(title);
  expect(secondLine()).toBe("translate(0px, 330px)");
  const restored = document.querySelector("#work-2 .tile-content")!;
  vi.spyOn(
    restored.querySelector(".cover-image")!,
    "getBoundingClientRect",
  ).mockReturnValue(new DOMRect(0, 0, 178, 350));
  for (let i = 0; i < 3; i++) {
    act(() => resizeTiles?.());
    expect(secondLine()).toBe("translate(0px, 368px)");
  }
  act(() => writeUiPref("display.katakanaGloss", "true"));
  expect(secondLine()).toBe("translate(0px, 346px)");
  act(() => writeUiPref("display.katakanaGloss", "false"));
  toggle(false);
  check(".tile-title", false);
  expect(space()).toBe(initial);
  fireEvent.click(screen.getByRole("button", { name: "文字列表" }));
  await screen.findByText(title);
  toggle(true);
  check(".row-title", true);
  act(() => writeUiPref("display.titleOnly", "true"));
  expect(document.querySelector(".row-title")?.textContent).toBe(
    title.slice(5),
  );
  check(".row-title", true);
  act(() => writeUiPref("display.titleOnly", "false"));
  expect(space()).toBe("1520px");
  const second = () =>
    document.querySelectorAll<HTMLElement>(".work-row:not(.work-head)")[1];
  expect(second().style.transform).toBe("translateY(76px)");
  act(() => writeUiPref("display.katakanaGloss", "true"));
  expect(second().style.height).toBe("86px");
  expect(space()).toBe("1720px");
  toggle(false);
  check(".row-title", false);
  expect(second().style.transform).toBe("translateY(76px)");
  expect(space()).toBe("1520px");
});

test("侧栏只保留最近二十次跳转，后退后新跳转清空前进记录", async () => {
  mockIPC(createLibraryMock(2, lifetime.signal), { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await screen.findByRole("listbox", { name: "封面墙" });
  const library = screen.getByRole("button", { name: "资料库" });
  const stats = screen.getByRole("button", { name: "数据统计" });
  const settings = screen.getByRole("button", { name: "设置" });
  for (let i = 0; i < 21; i++) fireEvent.click(i % 2 ? library : stats);
  for (let i = 0; i < 20; i++) {
    fireEvent.mouseDown(window, { button: 3 });
    expect((i % 2 ? stats : library).getAttribute("aria-current")).toBe("page");
  }
  fireEvent.mouseDown(window, { button: 3 });
  expect(stats.getAttribute("aria-current")).toBe("page");
  fireEvent.click(settings);
  fireEvent.mouseDown(window, { button: 4 });
  expect(settings.getAttribute("aria-current")).toBe("page");
  await screen.findByRole("heading", { name: "日志" });
});

test("显示选项可切换净化标题（隐藏括号内标签）", async () => {
  const { grid } = await library();
  const tile = grid.querySelector("#work-2")!;
  expect(tile.querySelector(".tile-meta")).toBeTruthy();
  fireEvent.click(screen.getByTitle("更多"));
  const toggle = screen.getByRole("switch", {
    name: "净化标题（隐藏括号内 Tag）",
  });
  fireEvent.click(toggle);
  expect(tile.querySelector(".tile-meta")).toBeTruthy();
  expect(tile.querySelector(".tile-title")).toBeTruthy();
  fireEvent.click(toggle);
  expect(tile.querySelector(".tile-meta")).toBeTruthy();
});

test("排序与更多菜单再点即收起、一步切换、外部点卡片不穿透、选当前排序零查询", async () => {
  const { invoke, grid } = await library();
  scroll(grid, 900);
  await waitFor(() => expect(grid.scrollTop).toBe(900));

  const queryCalls = () =>
    invoke.mock.calls.filter(([name]) => name === "library_query").length;
  const baseline = queryCalls();

  const sortBtn = screen.getByRole("button", { name: "排序：加入时间" });
  const moreBtn = screen.getByRole("button", { name: "更多" });

  // 首次点排序打开，再点排序关闭（连续开关两次零查询、不丢滚动）
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.click(sortBtn);
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.click(sortBtn);
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(queryCalls()).toBe(baseline);
  expect(grid.scrollTop).toBe(900);

  // 排序打开时点“更多”，一步关闭排序并打开更多
  fireEvent.click(sortBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.click(moreBtn);
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(screen.getByRole("dialog", { name: "更多" })).toBeTruthy();

  // 更多打开时点“排序”，一步关闭更多并打开排序
  fireEvent.click(sortBtn);
  expect(screen.queryByRole("dialog", { name: "更多" })).toBeNull();
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();

  // 选中当前已选中的排序项：收起菜单且零查询
  fireEvent.click(screen.getByRole("menuitemradio", { name: "加入时间" }));
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(queryCalls()).toBe(baseline);
  expect(grid.scrollTop).toBe(900);

  // 切换到随机后，再次点击“随机”零查询且不随机重排
  fireEvent.click(sortBtn);
  fireEvent.click(screen.getByRole("menuitemradio", { name: "随机" }));
  await waitFor(() => expect(queryCalls()).toBe(baseline + 1));
  const randomBtn = screen.getByRole("button", { name: "排序：随机" });
  fireEvent.click(randomBtn);
  fireEvent.click(screen.getByRole("menuitemradio", { name: "随机" }));
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(queryCalls()).toBe(baseline + 1);

  // 菜单打开时点击外部卡片：只关闭顶层菜单，绝不穿透打开作品详情
  const tile = grid.querySelector<HTMLElement>("[id^=work-]")!;
  fireEvent.click(randomBtn);
  expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
  fireEvent.pointerDown(tile);
  fireEvent.click(tile);
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(screen.queryByRole("dialog", { name: /详情/ })).toBeNull();
  expect(invoke.mock.calls.some(([name]) => name === "work_detail")).toBe(
    false,
  );
});

test("桌面菜单外部长按超 400ms 松手不穿透，pointercancel 与右键关闭后下一次左键正常响应", async () => {
  const { invoke, grid } = await library();
  const sortBtn = screen.getByRole("button", { name: "排序：加入时间" });
  const tile = grid.querySelector<HTMLElement>("#work-2")!;
  const outsideBtn = document.createElement("button");
  const outsideHits = vi.fn();
  outsideBtn.addEventListener("click", outsideHits);
  document.body.append(outsideBtn);

  try {
    // 1. 外部长按 >400ms（800ms）后松手并派发 click：仍被吞掉，不穿透打开详情
    vi.useFakeTimers();
    fireEvent.click(sortBtn);
    expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
    fireEvent.pointerDown(tile, { button: 0 });
    expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
    act(() => vi.advanceTimersByTime(800));
    fireEvent.pointerUp(tile, { button: 0 });
    fireEvent.click(tile);
    act(() => vi.advanceTimersByTime(400));
    expect(invoke.mock.calls.some(([name]) => name === "work_detail")).toBe(
      false,
    );

    // 2. 外部右键（button: 2）关闭菜单后立即左键点击外部元素：未安装吞点击监听，正常响应
    fireEvent.click(sortBtn);
    expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
    fireEvent.pointerDown(tile, { button: 2 });
    expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
    fireEvent.click(outsideBtn);
    expect(outsideHits).toHaveBeenCalledTimes(1);

    // 3. 外部按下后滑动触发 pointercancel：立即清理吞点击监听，随后立即点击外部元素正常响应
    fireEvent.click(sortBtn);
    expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
    fireEvent.pointerDown(tile, { button: 0 });
    expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
    fireEvent.pointerCancel(window);
    fireEvent.click(outsideBtn);
    expect(outsideHits).toHaveBeenCalledTimes(2);

    // 4. 触屏异步 GestureTap：pointerDown(touch) -> 600ms -> pointerUp(touch) -> 10ms -> click 仍被吞掉不穿透
    const touchEvent = (type: "pointerdown" | "pointerup") => {
      const ev = new Event(type, { bubbles: true, cancelable: true });
      Object.assign(ev, { button: 0, pointerType: "touch" });
      return ev;
    };
    fireEvent.click(sortBtn);
    expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
    fireEvent(tile, touchEvent("pointerdown"));
    expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
    act(() => vi.advanceTimersByTime(600));
    fireEvent(tile, touchEvent("pointerup"));
    act(() => vi.advanceTimersByTime(10));
    fireEvent.click(tile);
    act(() => vi.advanceTimersByTime(400));
    expect(invoke.mock.calls.some(([name]) => name === "work_detail")).toBe(
      false,
    );

    // 5. 触屏松手未触发 click 后 30ms 内发起下一次新 pointerDown+pointerUp+click：不被误吞，正常响应
    fireEvent.click(sortBtn);
    expect(screen.getByRole("menu", { name: "排序" })).toBeTruthy();
    fireEvent(tile, touchEvent("pointerdown"));
    expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
    fireEvent(tile, touchEvent("pointerup"));
    act(() => vi.advanceTimersByTime(30));
    fireEvent(outsideBtn, touchEvent("pointerdown"));
    fireEvent(outsideBtn, touchEvent("pointerup"));
    fireEvent.click(outsideBtn);
    expect(outsideHits).toHaveBeenCalledTimes(3);
  } finally {
    outsideBtn.remove();
  }
});

test("查询等待保留封面并标明上次结果，初始、空结果、失败和重试均不误报上次状态", async () => {
  vi.useFakeTimers();
  const mock = createLibraryMock(48, lifetime.signal);
  const queries: LibraryQuery[] = [];
  const pending: Array<{
    resolve: (value: LibraryQueryResult) => void;
    reject: (error: IpcError) => void;
  }> = [];
  mockIPC(
    (name, payload) => {
      if (name !== "library_query") return mock(name, payload);
      queries.push((payload as { args: LibraryQuery }).args);
      return new Promise<LibraryQueryResult>((resolve, reject) =>
        pending.push({ resolve, reject }),
      );
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  const count = () =>
    document.querySelector(".library-page .page-heading .collection-total")
      ?.textContent;
  const advance = async (ms: number) =>
    act(() => vi.advanceTimersByTimeAsync(ms));
  const show = async (...ids: number[]) =>
    act(async () => {
      pending.shift()!.resolve({ ids, total: ids.length });
    });
  const input = () => screen.getByRole("combobox", { name: "搜索作品" });
  const enter = (value: string) =>
    fireEvent.input(input(), { target: { value } });
  const empty = "没有符合条件的作品";
  await advance(225);
  expect(count() ?? "").not.toContain("正在检索");
  await advance(800);
  expect(count()).toBe("正在检索…");
  expect(screen.queryByText(empty)).toBeNull();
  await show(1, 2, 3);
  await advance(50);
  expect(count()).toBe("3 部作品");
  const cover = document.getElementById("work-2");
  expect(cover).toBeTruthy();
  enter("00002");
  await advance(230);
  expect(count()).toContain("上次结果");
  expect(count()).not.toContain("正在检索");
  await advance(2000);
  expect(count()).toBe("正在检索… 暂显示上次结果");
  expect(document.getElementById("work-2")).toBe(cover);
  enter("00003");
  await advance(230);
  enter("title:00004");
  await advance(230);
  expect(queries.map((q) => q.text)).toEqual([
    null,
    "00002",
    "00003",
    "title:00004",
  ]);
  const old = pending.shift()!;
  await show(2);
  await advance(500);
  expect(count()).toBe("正在检索… 暂显示上次结果");
  expect(document.getElementById("work-2")).toBe(cover);
  await show();
  await act(async () => old.resolve({ ids: [2], total: 1 }));
  await advance(10);
  expect(count()).toBe("0 部作品");
  expect(screen.getByText(empty)).toBeTruthy();
  enter("00005");
  await advance(200);
  await advance(1000);
  expect(count()).toBe("正在检索…");
  expect(screen.queryByText(empty)).toBeNull();
  const failure: IpcError = {
    code: "busy",
    message: "示例查询繁忙",
    detail: null,
    retryable: true,
  };
  const retry = () => screen.getByRole("button", { name: "重试" });
  for (let i = 0; i < 2; i++) {
    await act(async () => {
      pending.shift()!.reject(failure);
    });
    expect(
      screen.getByText(failure.message, { selector: ".empty-state *" }),
    ).toBeTruthy();
    expect(count() ?? "").not.toContain("正在检索");
    fireEvent.click(retry());
    expect(screen.queryByRole("button", { name: "重试" })).toBeNull();
    await advance(1250);
    expect(
      screen.queryByText(failure.message, { selector: ".empty-state *" }),
    ).toBeNull();
    expect(count()).toBe("正在检索…");
  }
  expect(queries.slice(-3).map((q) => q.text)).toEqual([
    "00005",
    "00005",
    "00005",
  ]);
  await show(5);
  await advance(65);
  expect(count()).toBe("1 部作品");
  expect(document.getElementById("work-5")).toBeTruthy();
  enter("00006");
  await advance(200);
  await advance(460);
  expect(count()).toContain("上次结果");
  fireEvent.click(screen.getByRole("button", { name: "删除全部" }));
  await advance(10);
  expect(queries.at(-1)?.text).toBeNull();
  const stale = pending.shift()!;
  expect(screen.queryByRole("button", { name: "重试" })).toBeNull();
  await show(1, 2, 3, 4, 5);
  await act(async () => stale.reject({ ...failure, message: "迟到的错误" }));
  expect(screen.queryByText("迟到的错误")).toBeNull();
  await advance(700);
  expect(count()).toBe("5 部作品");
  expect(document.getElementById("work-1")).toBeTruthy();
  expect(pending).toHaveLength(0);
});
