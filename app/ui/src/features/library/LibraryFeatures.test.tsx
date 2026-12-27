import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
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
import { displayDate } from "../../components/displays";
import { App } from "../../App";
import { BatchActions } from "./BatchActions";
import { CountedOption, WorkCountWidth } from "../../components/WorkCount";
import {
  commands,
  EVENTS,
  type IpcError,
  type LibraryFacets,
  type LibraryQuery,
  type TagDto,
  type SearchAssist,
} from "../../ipc";
import { createLibraryMock } from "../../mocks/libraryMock";
import { emitMockEvent } from "../../ipc/mockEvents";
import { defaultLibraryQuery } from "../../state/uiPrefs";

let lifetime: AbortController;
beforeEach(() => {
  lifetime = new AbortController();
});
afterEach(() => {
  lifetime.abort();
  cleanup();
  clearMocks();
  localStorage.clear();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

const author: TagDto = {
  id: 1,
  namespace: "author",
  name: "示例作者",
  workCount: 35,
};

function counts(count: number): LibraryFacets {
  return {
    total: count,
    formats: [{ format: "zip", count }],
    statuses: [{ status: "ok", count }],
    roots: [{ rootId: 1, count }],
    ratings: [
      { bucket: 7, count },
      { bucket: null, count: 3 },
    ],
    series: [{ seriesId: 1, name: "示例系列", count }],
    tags: [{ tag: author, count }],
  };
}

function setup(
  options: {
    count?: number;
    invoke?: (
      name: string,
      payload?: Parameters<ReturnType<typeof createLibraryMock>>[1],
    ) => unknown;
  } = {},
) {
  const mock = createLibraryMock(options.count ?? 8, lifetime.signal);
  const invoke = vi.fn(
    (name: string, payload?: Parameters<typeof mock>[1]) =>
      options.invoke?.(name, payload) ?? mock(name, payload),
  );
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  return {
    invoke,
    sent: <T,>(name: string) =>
      invoke.mock.calls
        .filter(([command]) => command === name)
        .map(([, payload]) => (payload as { args: T }).args),
  };
}

const button = (name: string | RegExp) => screen.getByRole("button", { name });
const search = () => screen.getByRole("combobox", { name: "搜索作品" });
const sample = (id: number) => "サンプル作品 " + String(id).padStart(5, "0");
async function advance(ms: number) {
  await act(() => vi.advanceTimersByTimeAsync(ms));
}

test("筛选各组发送对应查询，条件可以逐个移除和清除", async () => {
  const { sent } = setup({
    invoke: (name) => (name === "library_facets" ? counts(35) : undefined),
  });
  const queryIs = (fields: Partial<LibraryQuery>) =>
    waitFor(() =>
      expect(sent<LibraryQuery>("library_query").at(-1)).toMatchObject(fields),
    );
  fireEvent.click(button("筛选"));
  const bar = screen.getByRole("region", { name: "筛选条件" });
  await within(bar).findByRole("checkbox", { name: "ZIP 35 本" });
  fireEvent.click(button(/^评分下限/));
  expect(screen.queryByLabelText("各评分档位的作品数")).toBeNull();
  fireEvent.click(button("≥ 7 35 本"));
  await queryIs({ ratingMin: 7, ratingMax: null, unrated: false });
  fireEvent.click(await screen.findByRole("button", { name: "未评分 3 本" }));
  await queryIs({ ratingMin: null, ratingMax: null, unrated: true });
  within(screen.getByRole("group", { name: "正在筛选" })).getByText("未评分");
  fireEvent.click(
    await within(bar).findByRole("checkbox", { name: "ZIP 35 本" }),
  );
  await queryIs({ formats: ["zip"] });
  fireEvent.click(within(bar).getByRole("checkbox", { name: /^CBZ/ }));
  await queryIs({ formats: ["zip", "cbz"] });
  const status = within(bar).getByLabelText("状态筛选");
  expect(
    await within(status).findByRole("button", { name: "正常 35 本" }),
  ).toBeTruthy();
  expect(
    within(status)
      .getByRole("button", { name: /^全部/ })
      .getAttribute("aria-pressed"),
  ).toBe("true");
  fireEvent.click(within(status).getByRole("button", { name: "失效" }));
  await queryIs({ status: "missing" });
  expect(
    within(status)
      .getByRole("button", { name: "失效" })
      .getAttribute("aria-pressed"),
  ).toBe("true");

  fireEvent.click(button(/^系列：不限/));
  const series = screen.getByRole("searchbox", { name: "搜索系列" });
  fireEvent.change(series, { target: { value: "示例系" } });
  await screen.findByRole("button", { name: "示例系列 35 本" });
  fireEvent.keyDown(series, { key: "ArrowDown" });
  fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
  expect(document.activeElement).toBe(button("示例系列 35 本"));
  fireEvent.click(document.activeElement!);
  await queryIs({ seriesId: 1 });
  fireEvent.click(button(/^根目录：不限/));
  const root = screen.getByRole("searchbox", { name: "搜索根目录" });
  fireEvent.keyDown(root, { key: "Escape", isComposing: true });
  expect(root.isConnected).toBe(true);
  fireEvent.change(root, { target: { value: "示例资料库" } });
  await screen.findByRole("button", { name: "示例资料库 35 本" });
  fireEvent.keyDown(root, { key: "Enter" });
  await queryIs({ rootId: 1 });

  fireEvent.click(
    await screen.findByRole("button", { name: "示例作者 35 本" }),
  );
  await queryIs({ includeTags: [1], excludeTags: [] });
  fireEvent.click(button("作者：示例作者，改为排除"));
  await queryIs({ includeTags: [], excludeTags: [1] });
  fireEvent.click(button("作者：示例作者，改为包含"));
  await queryIs({ includeTags: [1], excludeTags: [] });
  const removeAuthor = button("移除条件 包含 作者：示例作者");
  expect(removeAuthor.querySelector("svg")).toBeTruthy();
  fireEvent.click(removeAuthor);
  await queryIs({ includeTags: [], excludeTags: [] });

  const tag = within(bar).getByRole("combobox", { name: "筛选 Tag" });
  fireEvent.change(tag, { target: { value: "个人：待" } });
  await screen.findByRole("option", { name: "待读" });
  expect(sent("tags_list").at(-1)).toMatchObject({
    namespace: "personal",
    prefix: "待",
  });
  fireEvent.keyDown(tag, { key: "ArrowDown" });
  fireEvent.keyDown(tag, { key: "Enter" });
  await queryIs({ includeTags: [3] });

  expect(button(/^筛选/).textContent).toBe("筛选7");
  fireEvent.change(search(), { target: { value: "示例" } });
  await queryIs({ text: "示例" });
  fireEvent.click(button("清除搜索和筛选"));
  await queryIs(defaultLibraryQuery);
  expect(screen.queryByRole("group", { name: "已生效条件" })).toBeNull();
});

test("分面计数等待 200 ms，丢弃后到的旧响应", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
  let finishOld: (value: LibraryFacets) => void = () => undefined;
  const old = new Promise<LibraryFacets>((resolve) => {
    finishOld = resolve;
  });
  let calls = 0;
  const { sent } = setup({
    invoke: (name, payload) =>
      name === "library_facets"
        ? ++calls === 1
          ? old
          : (payload as { args: LibraryQuery }).args.status === "all"
            ? counts(17)
            : counts(12)
        : undefined,
  });
  fireEvent.click(button("筛选"));
  await advance(199);
  expect(sent("library_facets")).toEqual([]);
  await advance(1);
  expect(
    sent<LibraryQuery>("library_facets").map(({ status }) => status),
  ).toEqual(["all"]);
  const status = within(screen.getByLabelText("状态筛选"));
  fireEvent.click(status.getByRole("button", { name: "失效" }));
  await advance(150);
  fireEvent.click(status.getByRole("button", { name: "正常" }));
  await advance(199);
  expect(sent("library_facets")).toHaveLength(1);
  await advance(1);
  expect(
    sent<LibraryQuery>("library_facets").map(({ status }) => status),
  ).toEqual(["all", "ok", "all"]);
  expect(screen.getByRole("checkbox", { name: "ZIP 12 本" })).toBeTruthy();
  expect(status.getByRole("button", { name: "全部 17 本" })).toBeTruthy();
  await act(async () => finishOld(counts(99)));
  expect(screen.getByRole("checkbox", { name: "ZIP 12 本" })).toBeTruthy();
  expect(screen.queryByRole("checkbox", { name: "ZIP 99 本" })).toBeNull();
});

test("后台事件频繁且分面请求耗时超过两秒时，仍按两秒节奏更新计数", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
  let count = 8;
  const { sent } = setup({
    invoke: (name) => {
      if (name !== "library_facets") return;
      const value = counts(++count);
      const delay = count === 11 ? 5000 : 2600;
      return new Promise((resolve) => setTimeout(() => resolve(value), delay));
    },
  });
  const changed = () =>
    act(() =>
      emitMockEvent(EVENTS.libraryChanged, {
        added: [],
        updated: [],
        removed: [],
        reset: true,
      }),
    );
  fireEvent.click(button("筛选"));
  await advance(200);
  let elapsed = 0;
  for (const [at, requests, visible] of [
    [500, 1],
    [1000, 1],
    [1500, 1],
    [1999, 1],
    [2000, 2],
    [2500, 2],
    [2600, 2, 9],
    [3000, 2, 9],
    [3500, 2, 9],
    [3999, 2, 9],
    [4000, 3, 9],
    [4500, 3, 9],
    [4600, 3, 10],
  ]) {
    await changed();
    await advance(at - elapsed);
    elapsed = at;
    expect(sent("library_facets")).toHaveLength(requests);
    expect(
      screen.getByRole("checkbox", {
        name: visible ? `ZIP ${visible} 本` : "ZIP",
      }),
    ).toBeTruthy();
  }
  await changed();
  await advance(1400);
  expect(sent("library_facets")).toHaveLength(4);
  await advance(2600);
  expect(screen.getByRole("checkbox", { name: "ZIP 12 本" })).toBeTruthy();
  await advance(400);
  expect(screen.getByRole("checkbox", { name: "ZIP 12 本" })).toBeTruthy();
  expect(screen.queryByRole("checkbox", { name: "ZIP 11 本" })).toBeNull();
});

test("排序菜单支持方向键、Enter 选中并查询、Esc 关闭后还原焦点", async () => {
  const { sent } = setup();
  const trigger = await screen.findByRole("button", { name: "排序：加入时间" });
  fireEvent.click(trigger);
  const menu = within(screen.getByRole("menu", { name: "排序" }));
  const current = menu.getByRole("menuitemradio", { name: "加入时间" });
  expect(current.getAttribute("aria-checked")).toBe("true");
  expect(document.activeElement).toBe(current);
  fireEvent.keyDown(current, { key: "ArrowDown" });
  const title = menu.getByRole("menuitemradio", { name: "标题" });
  expect(document.activeElement).toBe(title);
  fireEvent.keyDown(title, { key: "Enter" });
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)).toMatchObject({
      sort: "title",
      randomSeed: null,
    }),
  );
  expect(document.activeElement).toBe(trigger);
  expect(trigger.getAttribute("aria-label")).toBe("排序：标题");
  fireEvent.keyDown(trigger, { key: "ArrowUp" });
  const random = screen.getByRole("menuitemradio", { name: "随机" });
  expect(document.activeElement).toBe(random);
  fireEvent.keyDown(random, { key: "Escape" });
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(document.activeElement).toBe(trigger);

  fireEvent.keyDown(trigger, { key: "ArrowDown" });
  expect(document.activeElement).toBe(
    screen.getByRole("menuitemradio", { name: "标题" }),
  );
  const outside = search();
  act(() => outside.focus());
  expect(screen.queryByRole("menu", { name: "排序" })).toBeNull();
  expect(document.activeElement).toBe(outside);
});

test("数量从 4ch 起只增不减，零值隐藏并仅弱化未选中的名称", () => {
  function options(count: number, selected = false) {
    return (
      <WorkCountWidth>
        <CountedOption label="示例" count={count} selected={selected} />
        <CountedOption label="另一项" count={2} />
      </WorkCountWidth>
    );
  }
  const { container, rerender, unmount } = render(options(9));
  const number = screen.getByRole("img", { name: "9 本" });
  expect(number.textContent).toBe("9");
  const other = screen.getByRole("img", { name: "2 本" });
  for (const count of [9, 10, 999, 1000]) {
    rerender(options(count));
    expect(number.style.minWidth).toBe("4ch");
    expect(other.style.minWidth).toBe("4ch");
  }
  for (const count of [10000, 9, 0]) {
    rerender(options(count));
    expect(number.style.minWidth).toBe("5ch");
    expect(other.style.minWidth).toBe("5ch");
  }
  expect(screen.queryByLabelText("0 本")).toBeNull();
  expect(number.textContent).toBe("");
  expect(container.firstElementChild?.getAttribute("data-empty")).toBe("true");
  rerender(options(0, true));
  expect(container.firstElementChild?.getAttribute("data-empty")).toBe("false");
  unmount();
  render(options(9));
  expect(screen.getByRole("img", { name: "9 本" }).style.minWidth).toBe("4ch");
});

test("系列和根目录长名称显示完整提示并使用单行省略样式", async () => {
  const long = "示例长名称".repeat(32);
  const mock = createLibraryMock(8, lifetime.signal);
  setup({
    invoke: (name) => {
      if (name === "library_facets")
        return {
          ...counts(35),
          series: [{ seriesId: 1, name: long, count: 35 }],
        };
      if (name === "roots_list") {
        const roots = mock(name);
        if (Array.isArray(roots))
          return roots.map((root) => ({ ...root, displayName: long }));
      }
    },
  });
  fireEvent.click(button("筛选"));
  for (const label of ["系列", "根目录"]) {
    fireEvent.click(button(label + "：不限"));
    const option = await screen.findByRole("button", {
      name: long + " 35 本",
    });
    expect(option.getAttribute("title")).toBe(long);
    const name = within(option).getByText(long);
    expect(getComputedStyle(name).textOverflow).toBe("ellipsis");
    expect(getComputedStyle(name).whiteSpace).toBe("nowrap");
    fireEvent.keyDown(screen.getByRole("searchbox", { name: "搜索" + label }), {
      key: "Escape",
    });
  }
});

test("矮窗口中的系列浮层限制高度并滚动到第十行以后的选中项", async () => {
  const names = Array.from({ length: 12 }, (_, index) => ({
    seriesId: index + 1,
    name: "示例系列 " + (index + 1),
    count: 8,
  }));
  setup({
    invoke: (name) =>
      name === "library_facets" ? { ...counts(8), series: names } : undefined,
  });
  vi.spyOn(document.documentElement, "clientHeight", "get").mockReturnValue(
    600,
  );
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(
    function (this: HTMLElement) {
      if (this.tagName === "MAIN") return new DOMRect(176, 60, 784, 500);
      if (this.classList.contains("viewport-popover-panel"))
        return new DOMRect(200, 260, 480, 300);
      if (this.classList.contains("facet-picker-options"))
        return new DOMRect(212, 300, 456, 240);
      if (this.parentElement?.classList.contains("facet-picker-options")) {
        const row = Array.from(this.parentElement.children).indexOf(this);
        return new DOMRect(212, 300 + 32 * row, 456, 32);
      }
      return new DOMRect();
    },
  );
  fireEvent.click(button("筛选"));
  fireEvent.click(button("系列：不限"));
  const last = await screen.findByRole("button", { name: "示例系列 12 8 本" });
  fireEvent.click(last);
  fireEvent.click(
    within(screen.getByRole("region", { name: "筛选条件" })).getByRole(
      "button",
      { name: "系列：示例系列 12" },
    ),
  );
  await waitFor(() => {
    const list = screen.getByRole("group", { name: "系列选项" });
    expect(list.scrollTop).toBe(176);
  });
  const panel = screen.getByRole("dialog", { name: "系列" });
  expect(panel.style.maxHeight).toBe("292px");
});

test("搜索和补全防抖，支持命名空间前缀且保留已有词与排除符", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  let resolveOld: (value: SearchAssist) => void = () => undefined;
  const old = new Promise<SearchAssist>((resolve) => {
    resolveOld = resolve;
  });
  const { sent } = setup({
    invoke: (name, payload) =>
      name === "search_assist" &&
      (payload as { args: { text: string } }).args.text === "候"
        ? old
        : undefined,
  });
  await advance(0);
  expect(search().getAttribute("placeholder")).toBe(
    "搜索标题、Tag… 例如 author:名字",
  );
  const searchBox = search().closest(".search-box");
  expect(searchBox?.querySelector(":scope > svg")).toBeTruthy();
  expect(searchBox?.querySelector("input")).toBe(search());
  fireEvent.change(search(), { target: { value: "候" } });
  await advance(200);
  expect(sent("search_assist")).toEqual([{ text: "候", limit: 8 }]);
  fireEvent.change(search(), { target: { value: "临时" } });
  await advance(120);
  fireEvent.change(search(), {
    target: { value: 'title:"示例作品" -AUTHOR：示' },
  });
  expect(screen.getByText(/空格分隔关键词/u)).toBeTruthy();
  await advance(149);
  expect(sent("search_assist")).toHaveLength(1);
  expect(sent<LibraryQuery>("library_query").at(-1)?.text).toBe("候");
  await advance(1);
  expect(sent("search_assist").at(-1)).toEqual({
    text: 'title:"示例作品" -AUTHOR：示',
    limit: 8,
  });
  await advance(50);
  expect(sent<LibraryQuery>("library_query").at(-1)?.text).toBe(
    'title:"示例作品" -AUTHOR：示',
  );
  const options = screen.getByRole("listbox", { name: "搜索作品建议" });
  expect(
    within(options).getByRole("option", { name: /^示例作者/ }),
  ).toBeTruthy();
  await act(async () =>
    resolveOld({
      suggestions: [
        {
          tag: { ...author, name: "过期建议" },
          matchedAlias: null,
          workCount: 2,
        },
      ],
      related: ["过期"],
    }),
  );
  expect(
    within(options).queryByRole("option", { name: /^过期建议/ }),
  ).toBeNull();
  fireEvent.keyDown(search(), { key: "ArrowDown" });
  fireEvent.keyDown(search(), { key: "Enter" });
  expect(search()).toHaveProperty("value", 'title:"示例作品" -author:示例作者');
  await advance(200);
  expect(sent<LibraryQuery>("library_query").at(-1)?.text).toBe(
    'title:"示例作品" -author:示例作者',
  );
  expect(
    sent<LibraryQuery>("library_query").some(({ text }) => text === "临时"),
  ).toBe(false);
});

test("搜索展示名字、数量和已包括提示，只搜原词仅作用于当前搜索", async () => {
  const { sent } = setup({
    invoke: (name) =>
      name === "search_assist"
        ? {
            suggestions: [
              {
                tag: { ...author, namespace: "ip", name: "粥" },
                matchedAlias: "明日方舟",
                workCount: 12,
              },
            ],
            related: ["粥", "zmd"],
          }
        : undefined,
  });
  fireEvent.change(search(), { target: { value: "明日方舟" } });
  const option = await screen.findByRole("option", {
    name: /粥 · 明日方舟 12 本/,
  });
  expect(screen.getByText(/已包括：粥、zmd/)).toBeTruthy();
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)?.text).toBe("明日方舟"),
  );
  fireEvent.click(button("只搜原词"));
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)?.expandAliases).toBe(
      false,
    ),
  );
  expect(screen.queryByText(/已包括/)).toBeNull();
  fireEvent.click(option);
  expect(search()).toHaveProperty("value", "ip:粥");
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)).toMatchObject({
      text: "ip:粥",
      expandAliases: true,
    }),
  );
});

test("恢复开合与查询偏好，保留合法引用并丢弃非法字段和已删除引用", async () => {
  localStorage.setItem("benzi.ui.filterBarOpen", "true");
  localStorage.setItem(
    "benzi.ui.libraryQuery",
    JSON.stringify({
      text: "00001",
      includeTags: [1, 1, 999, "3"],
      excludeTags: [1, 997],
      rootId: 999,
      seriesId: 1,
      ratingMin: 8,
      ratingMax: 6,
      unrated: false,
      formats: ["zip", "rar", "zip"],
      status: "offline",
      sort: "random",
      randomSeed: 55,
      descending: "invalid",
    }),
  );
  const { sent } = setup();
  await screen.findByRole("region", { name: "筛选条件" });
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)).toEqual({
      ...defaultLibraryQuery,
      text: "00001",
      includeTags: [1],
      seriesId: 1,
      formats: ["zip"],
      ratingMin: 8,
      sort: "random",
    }),
  );
  expect(button("移除条件 包含 作者：示例作者")).toBeTruthy();
  expect(button("移除条件 系列：示例系列")).toBeTruthy();
  expect(search()).toHaveProperty("value", "00001");
  fireEvent.click(button(/^筛选/));
  expect(localStorage.getItem("benzi.ui.filterBarOpen")).toBe("false");
  const saved = JSON.parse(
    localStorage.getItem("benzi.ui.libraryQuery") ?? "{}",
  ) as LibraryQuery;
  expect(saved).not.toHaveProperty("randomSeed");
  expect(saved.includeTags).toEqual([1]);
  expect(screen.queryByRole("alert")).toBeNull();
});

test("恢复时仅移除已删除的系列条件", async () => {
  localStorage.setItem(
    "benzi.ui.libraryQuery",
    JSON.stringify({ seriesId: 999, unrated: true, ratingMin: 6, rootId: 1 }),
  );
  const { sent } = setup();
  await screen.findByRole("combobox", { name: "搜索作品" });
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)).toEqual({
      ...defaultLibraryQuery,
      rootId: 1,
      unrated: true,
    }),
  );
  expect(screen.queryByRole("alert")).toBeNull();
});

test.each(["封面墙", "文字列表"] as const)(
  "%s 支持点选、范围、全选、取消和结果收缩，保留详情与双击阅读",
  async (view) => {
    const { invoke } = setup();
    if (view === "文字列表") fireEvent.click(button(view));
    const viewport =
      (
        await screen.findByRole(view === "封面墙" ? "listbox" : "grid", {
          name: view === "封面墙" ? "封面墙" : "作品列表",
        })
      ).querySelector(".virtual-scroll") ??
      screen.getByRole("listbox", { name: "封面墙" });
    const item = (id: number) =>
      viewport.querySelector<HTMLElement>("#work-" + id)!;
    const selected = (id: number) => item(id).getAttribute("aria-selected");
    const selection = () => screen.queryByRole("group", { name: "批量操作" });
    await screen.findByText(sample(1));
    fireEvent.click(item(1), { ctrlKey: true });
    expect(selected(1)).toBe("true");
    expect(item(1).querySelector(".selection-check")?.textContent).toBe("✓");
    fireEvent.click(item(1), { ctrlKey: true });
    expect(selected(1)).toBe("false");
    fireEvent.click(item(1), { ctrlKey: true });
    fireEvent.click(item(3), { shiftKey: true });
    expect([1, 2, 3].map(selected)).toEqual(["true", "true", "true"]);
    expect(screen.getByText("已选 3 本")).toBeTruthy();
    fireEvent.keyDown(viewport, { key: "a", ctrlKey: true });
    expect(screen.getByText("已选 8 本")).toBeTruthy();
    fireEvent.keyDown(viewport, { key: "Escape" });
    expect(selection()).toBeNull();

    fireEvent.keyDown(viewport, { key: "A", ctrlKey: true });
    fireEvent.change(search(), { target: { value: "00002" } });
    await screen.findByText("已选 1 本");
    expect(selected(2)).toBe("true");
    fireEvent.change(search(), { target: { value: "" } });
    await screen.findByText(sample(1));
    expect(selected(1)).toBe("false");
    expect(button("多选").getAttribute("aria-pressed")).toBe("true");
    fireEvent.keyDown(viewport, { key: "Escape" });
    fireEvent.click(item(1), { detail: 1 });
    const drawer = await screen.findByRole("dialog", { name: "作品摘要" });
    await within(drawer).findByRole("heading", { name: sample(1) });
    expect(selection()).toBeNull();
    fireEvent.click(within(drawer).getByRole("button", { name: "关闭摘要" }));

    fireEvent.click(item(2), { detail: 1 });
    fireEvent.click(item(2), { detail: 2 });
    fireEvent.doubleClick(item(2));
    await within(
      await screen.findByRole("dialog", { name: "查看器" }),
    ).findByRole("slider");
    expect(invoke).toHaveBeenCalledWith("edition_open", {
      args: { editionId: 2 },
    });
    expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
  },
);

test("全选后筛选返回前无法批量修改旧结果", async () => {
  let finishQuery: (() => void) | undefined;
  const { sent } = setup({
    invoke: (name, payload) => {
      if (
        name === "library_query" &&
        (payload as { args: LibraryQuery }).args.status === "missing"
      )
        return new Promise((resolve) => {
          finishQuery = () => resolve({ ids: [], total: 0 });
        });
    },
  });
  await screen.findByText(sample(1));
  vi.useFakeTimers();
  const grid = screen.getByRole("listbox", { name: "封面墙" });
  fireEvent.keyDown(grid, { key: "a", ctrlKey: true });
  await advance(500);
  expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
  expect(screen.getByText("已选 8 本")).toBeTruthy();

  fireEvent.click(button("筛选"));
  fireEvent.click(button("批量设评分"));
  fireEvent.click(button(/^失效/));
  await advance(0);
  expect(finishQuery).toBeTypeOf("function");
  fireEvent.keyDown(grid, { key: "a", ctrlKey: true });
  expect(screen.queryByRole("button", { name: "清除评分" })).toBeNull();
  await act(() => finishQuery?.());
  expect(screen.queryByRole("group", { name: "批量操作" })).toBeNull();
  expect(sent("works_set_rating")).toEqual([]);
});

test("批量加标签、移除标签、评分和清除评分回传正确参数及反馈", async () => {
  const { invoke } = setup();
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  fireEvent.keyDown(grid, { ctrlKey: true, key: "a" });
  const workIds = [1, 2, 3, 4, 5, 6, 7, 8];
  fireEvent.click(button("批量加 Tag"));
  const input = screen.getByRole("combobox", { name: "Tag 名称" });
  fireEvent.change(input, { target: { value: "personal:批测" } });
  fireEvent.keyDown(input, { key: "Enter" });
  await screen.findByText("已给 8 本加上「批测」");
  expect(invoke).toHaveBeenCalledWith("works_add_tag", {
    args: { workIds, namespace: "personal", name: "批测" },
  });
  fireEvent.click(button("批量移除 Tag"));
  expect(invoke).toHaveBeenCalledWith("works_tag_counts", {
    args: { workIds },
  });
  fireEvent.click(
    await screen.findByRole("button", { name: "个人：批测 8 本" }),
  );
  await screen.findByText("已从 8 本移除「批测」");
  expect(invoke).toHaveBeenCalledWith("works_remove_tag", {
    args: { workIds, tagId: 5 },
  });

  fireEvent.click(button("批量设评分"));
  fireEvent.click(button("4 颗心"));
  fireEvent.click(button("应用评分"));
  await screen.findByText("已给 8 本设为 8 分");
  expect(invoke).toHaveBeenCalledWith("works_set_rating", {
    args: { workIds, rating: 8 },
  });
  fireEvent.click(button("批量设评分"));
  fireEvent.click(button("清除评分"));
  await screen.findByText("已清除 8 本的评分");
  expect(invoke).toHaveBeenCalledWith("works_set_rating", {
    args: { workIds, rating: null },
  });
  fireEvent.click(button("取消选择"));
  expect(screen.queryByRole("group", { name: "批量操作" })).toBeNull();
});

test("批量操作失败通过统一报告，保留选择和重试入口", async () => {
  const { invoke } = setup({
    invoke: (name) => {
      if (name === "works_set_rating")
        throw {
          code: "busy",
          message: "示例批量写入失败",
          retryable: true,
          detail: null,
        } satisfies IpcError;
    },
  });
  fireEvent.keyDown(await screen.findByRole("listbox", { name: "封面墙" }), {
    ctrlKey: true,
    key: "a",
  });
  fireEvent.click(button("批量设评分"));
  fireEvent.click(button("清除评分"));
  await screen.findByText("示例批量写入失败");
  expect(invoke).toHaveBeenCalledWith("app_log", {
    args: { level: "warn", message: "ui 错误 code=busy retryable=true" },
  });
  expect(screen.getByText("已选 8 本")).toBeTruthy();
  expect(button("清除评分")).toHaveProperty("disabled", false);
  expect(screen.queryByText("已清除 8 本的评分")).toBeNull();
});

test("重新选择时仍等待前一笔批量写入", async () => {
  let finishWrite: (() => void) | undefined;
  const { sent } = setup({
    invoke: (name) => {
      if (name === "works_set_rating")
        return new Promise((resolve) => {
          finishWrite = () => resolve(null);
        });
    },
  });
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  function selectAll() {
    fireEvent.keyDown(grid, { ctrlKey: true, key: "a" });
  }
  selectAll();
  fireEvent.click(button("批量设评分"));
  fireEvent.click(button("清除评分"));
  fireEvent.click(button("取消选择"));
  selectAll();
  fireEvent.click(button("批量设评分"));
  expect(button("清除评分")).toHaveProperty("disabled", true);
  expect(sent("works_set_rating")).toHaveLength(1);

  await act(() => finishWrite?.());
  expect(button("清除评分")).toHaveProperty("disabled", false);
  expect(screen.getByText("已清除 8 本的评分")).toBeTruthy();
});

test("详情悬停展示显示名和所有其他名字", async () => {
  setup({
    invoke: (name) =>
      name === "tags_usage"
        ? {
            items: [{ tag: author, otherNames: ["合成笔名", "旧署名"] }],
            next: null,
          }
        : undefined,
  });
  fireEvent.click(await screen.findByText(sample(1)));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  const chip = await screen.findByRole("button", { name: "筛选 Tag 示例作者" });
  fireEvent.mouseOver(chip);
  await waitFor(() => expect(chip.title).toBe("示例作者 · 合成笔名 · 旧署名"));
});

test("关闭搜索偏好后列表和分面都只查原词", async () => {
  localStorage.setItem("benzi.ui.search.expandIp", "false");
  localStorage.setItem("benzi.ui.filterBarOpen", "true");
  const { sent } = setup({
    invoke: (name) =>
      name === "search_assist"
        ? { suggestions: [], related: ["粥"] }
        : undefined,
  });
  fireEvent.change(search(), { target: { value: "明日方舟" } });
  await waitFor(() => {
    for (const command of ["library_query", "library_facets"])
      expect(sent<LibraryQuery>(command).at(-1)).toMatchObject({
        text: "明日方舟",
        expandAliases: false,
      });
  });
  expect(screen.queryByText(/已包括/)).toBeNull();
});

test("详情补全按命名空间分组，回车添加，两次退格删除，单击标签套用筛选", async () => {
  const { sent, invoke } = setup();
  fireEvent.click(button("筛选"));
  fireEvent.click(await screen.findByText(sample(1)));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  const drawer = within(
    await screen.findByRole("region", { name: "作品详情" }),
  );
  expect(await drawer.findByRole("heading", { name: "Tag" })).toBeTruthy();
  expect(drawer.queryByRole("heading", { name: /^版本/ })).toBeNull();
  const input = drawer.getByRole("combobox", { name: "Tag 名称" });
  fireEvent.change(input, { target: { value: "示例" } });
  const all = await drawer.findByRole("listbox", { name: "Tag 名称建议" });
  expect(within(all).getByRole("group", { name: "作者" })).toBeTruthy();
  expect(within(all).getByRole("group", { name: "属性" })).toBeTruthy();
  fireEvent.change(input, { target: { value: "个人:待" } });
  await drawer.findByRole("option", { name: "待读" });
  fireEvent.keyDown(input, { key: "ArrowDown" });
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() => expect(input).toHaveProperty("value", ""));
  expect(invoke).toHaveBeenCalledWith("work_add_tag", {
    args: { workId: 1, namespace: "personal", name: "待读" },
  });

  const chip = drawer
    .getByRole("button", { name: "筛选 Tag 待读" })
    .closest("li");
  fireEvent.keyDown(input, { key: "Backspace" });
  expect(chip?.getAttribute("data-highlighted")).toBe("true");
  expect(sent("work_remove_tag")).toEqual([]);
  fireEvent.keyDown(input, { key: "Backspace", repeat: true });
  expect(sent("work_remove_tag")).toEqual([]);
  fireEvent.keyDown(input, { key: "Backspace" });
  await waitFor(() =>
    expect(drawer.queryByRole("button", { name: "筛选 Tag 待读" })).toBeNull(),
  );
  expect(sent("work_remove_tag")).toEqual([{ workId: 1, tagId: 3 }]);

  fireEvent.click(drawer.getByRole("button", { name: "筛选 Tag 示例作者" }));
  expect(screen.queryByRole("region", { name: "作品详情" })).toBeNull();
  expect(
    screen.getByRole("button", { name: "移除条件 包含 作者：示例作者" }),
  ).toBeTruthy();
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)?.includeTags).toEqual([
      1,
    ]),
  );
});

test("详情删除独立，点标签或系列清除其他条件并保留排序", async () => {
  localStorage.setItem(
    "benzi.ui.libraryQuery",
    JSON.stringify({
      ...defaultLibraryQuery,
      text: "00001",
      formats: ["zip"],
      sort: "title",
    }),
  );
  const { sent } = setup();
  fireEvent.click(button(/^待确认/));
  fireEvent.click(
    await screen.findByRole("button", { name: "打开" + sample(1) + "的详情" }),
  );
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  fireEvent.click(
    await screen.findByRole("button", { name: "删除 Tag 示例属性" }),
  );
  expect(screen.getByRole("region", { name: "作品详情" })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "取消" }));
  fireEvent.click(button("筛选 Tag 示例作者"));
  const base = { ...defaultLibraryQuery, sort: "title" };
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)).toEqual({
      ...base,
      includeTags: [1],
    }),
  );
  expect(search()).toHaveProperty("value", "");
  expect(button("移除条件 包含 作者：示例作者")).toBeTruthy();
  fireEvent.click(await screen.findByText(sample(1)));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  const dialog = within(
    await screen.findByRole("region", { name: "作品详情" }),
  );
  fireEvent.click(await dialog.findByRole("button", { name: "示例系列" }));
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)).toEqual({
      ...base,
      seriesId: 1,
    }),
  );
  fireEvent.click(button("移除条件 系列：示例系列"));
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)).toEqual(base),
  );
});

test("侧栏独立显示 Tag 管理与待确认，文件夹折叠保留选中状态", async () => {
  setup();
  const nav = within(screen.getByRole("navigation", { name: "主导航" }));
  const pending = await nav.findByRole("button", { name: /待确认\s*\d+/ });
  const total = pending.querySelector(".sidebar-count")?.textContent;
  expect(
    nav
      .getAllByRole("button")
      .filter((el) => !el.classList.contains("sidebar-collection-toggle"))
      .map((el) => el.textContent?.replace(/\d+/g, "")),
  ).toEqual([
    "主页",
    "资料库",
    "阅读历史",
    "系列",
    "合集",
    "收藏",
    "Tag 管理",
    "待确认",
    "文件夹",
    "根目录",
    "文件夹含义",
    "数据统计",
    "重复作品",
  ]);
  const tags = nav.getByRole("button", { name: "Tag 管理" });
  fireEvent.click(tags);
  expect(tags.getAttribute("aria-current")).toBe("page");
  expect(pending.querySelector(".sidebar-count")?.textContent).toBe(total);
  fireEvent.click(nav.getByRole("button", { name: "根目录" }));
  const folders = nav.getByRole("button", { name: "文件夹" });
  fireEvent.click(folders);
  expect(folders.getAttribute("aria-current")).toBe("page");
  expect(localStorage.getItem("benzi.ui.sidebar.groups")).toBeTruthy();
  cleanup();
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  expect(
    within(screen.getByRole("navigation", { name: "主导航" })).getByRole(
      "button",
      { name: "Tag 管理" },
    ),
  ).toBeTruthy();
  expect(button("文件夹").getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByRole("button", { name: "根目录" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Tag 设置" })).toBeNull();
});

test("根目录卡片显示索引副本时间或占位符", async () => {
  const now = Date.now();
  vi.spyOn(Date, "now").mockReturnValue(now);
  setup();
  fireEvent.click(button("根目录"));
  const labels = await screen.findAllByText("索引副本");
  expect(labels.map((label) => label.nextElementSibling?.textContent)).toEqual([
    displayDate(now - 1800000),
    "—",
  ]);
});

test("正在筛选在面板外同步所有条件，单项移除和全部清除保留搜索与排序", async () => {
  const keep = { text: "合成搜索", sort: "title", descending: false };
  localStorage.setItem(
    "benzi.ui.libraryQuery",
    JSON.stringify({
      ...keep,
      includeTags: [1],
      excludeTags: [3],
      formats: ["zip"],
      status: "missing",
      ratingMin: 7,
      ratingMax: 9,
      rootId: 1,
      seriesId: 1,
    }),
  );
  const { sent } = setup();
  const strip = within(await screen.findByRole("group", { name: "正在筛选" }));
  expect(screen.queryByLabelText("筛选条件")).toBeNull();
  for (const label of [
    "作者：示例作者",
    "排除 个人：待读",
    "格式：ZIP",
    "状态：失效",
    "评分 ≥ 7",
    "评分 ≤ 9",
    "根目录：示例资料库",
    "系列：示例系列",
  ])
    strip.getByText(label);
  expect(strip.queryByText(/合成搜索/)).toBeNull();
  fireEvent.click(strip.getByText("评分 ≥ 7"));
  screen.getByRole("region", { name: "筛选条件" });
  for (const control of [
    strip.getByLabelText("移除条件 评分 ≥ 7"),
    button("移除条件 搜索：合成搜索"),
  ]) {
    expect(control.querySelector("svg")?.getAttribute("data-icon")).toBe(
      "close",
    );
    expect(control.textContent).not.toContain("×");
  }
  fireEvent.click(strip.getByLabelText("移除条件 评分 ≥ 7"));
  await waitFor(() =>
    expect(sent("library_query").at(-1)).toMatchObject({
      ...keep,
      ratingMin: null,
      ratingMax: 9,
      includeTags: [1],
    }),
  );
  fireEvent.click(strip.getByText("全部清除"));
  await waitFor(() =>
    expect(sent("library_query").at(-1)).toMatchObject({
      ...defaultLibraryQuery,
      ...keep,
    }),
  );
  expect(screen.queryByRole("group", { name: "正在筛选" })).toBeNull();
  fireEvent.click(button("移除条件 搜索：合成搜索"));
  await waitFor(() =>
    expect(sent("library_query").at(-1)).toMatchObject({
      text: defaultLibraryQuery.text,
    }),
  );
});
function saveCollection(name: string) {
  fireEvent.click(button("保存为合集"));
  const modal = within(screen.getByRole("dialog"));
  modal.getByRole("heading", { name: "保存为合集" });
  modal.getByRole("textbox", { name: "合集名称" });
  expect(modal.getAllByRole("button").map((b) => b.textContent)).toEqual([
    "取消",
    "保存",
  ]);
  fillName(name);
}
function fillName(name: string) {
  const dialog = within(screen.getByRole("dialog"));
  fireEvent.change(dialog.getByLabelText("合集名称"), {
    target: { value: name },
  });
  fireEvent.click(dialog.getByText("保存"));
}
function collectionMenu(name: string, command: string) {
  fireEvent.contextMenu(screen.getByTitle(name));
  fireEvent.click(
    within(screen.getByRole("menu", { name: "合集操作" })).getByText(command),
  );
}

test("合集保存、重名提示、计数、替换筛选与侧键历史、更新高亮", async () => {
  localStorage.setItem(
    "benzi.ui.libraryQuery",
    JSON.stringify({ formats: ["zip"] }),
  );
  const { sent } = setup();
  await screen.findByText("保存为合集");
  saveCollection("压缩包");
  const row = await screen.findByTitle("压缩包");
  expect(row.getAttribute("aria-current")).toBe("page");
  expect(row.querySelector(".sidebar-count")?.textContent).toBe("3");
  saveCollection("压缩包");
  screen.getByText("合集名称已存在");
  fireEvent.click(within(screen.getByRole("dialog")).getByText("取消"));
  fireEvent.click(button("全部清除"));
  expect(row.hasAttribute("aria-current")).toBe(false);
  fireEvent.click(row);
  const formats = () => sent<LibraryQuery>("library_query").at(-1)?.formats;
  await waitFor(() => expect(formats()).toEqual(["zip"]));
  fireEvent.mouseDown(window, { button: 3 });
  await waitFor(() => expect(formats()).toEqual([]));
  fireEvent.mouseDown(window, { button: 4 });
  await waitFor(() => expect(formats()).toEqual(["zip"]));
  fireEvent.click(button("全部清除"));
  fireEvent.click(button("更新合集"));
  await waitFor(() =>
    expect(screen.getByTitle("压缩包").getAttribute("aria-current")).toBe(
      "page",
    ),
  );
  await waitFor(() =>
    expect(screen.getByTitle("压缩包").textContent).toBe("压缩包8"),
  );
  fireEvent.click(button("收起侧栏"));
  expect(screen.queryByTitle("压缩包")).toBeNull();
  expect(button("收藏")).toBeTruthy();
  expect(button("合集")).toBeTruthy();
  fireEvent.click(button("展开侧栏"));
  expect(
    (await screen.findByTitle("压缩包")).getAttribute("aria-current"),
  ).toBe("page");
  fireEvent.click(button("收起合集"));
  fireEvent.click(button("收起侧栏"));
  fireEvent.click(button("展开侧栏"));
  expect(button("展开合集")).toBeTruthy();
  expect(screen.queryByTitle("压缩包")).toBeNull();
});

test("合集右键改名、上下移动、更新和确认删除", async () => {
  localStorage.setItem(
    "benzi.ui.libraryQuery",
    JSON.stringify({ unrated: true }),
  );
  const { sent } = setup();
  await screen.findByText("保存为合集");
  saveCollection("甲集");
  await screen.findByTitle("甲集");
  saveCollection("乙集");
  await screen.findByTitle("乙集");
  collectionMenu("乙集", "重命名");
  fillName("丙集");
  await screen.findByTitle("丙集");
  const order = () =>
    Array.from(document.querySelectorAll(".collection-list button"), (row) =>
      row.getAttribute("title"),
    );
  collectionMenu("丙集", "上移");
  await waitFor(() => expect(order()).toEqual(["丙集", "甲集"]));
  collectionMenu("丙集", "下移");
  await waitFor(() => expect(order()).toEqual(["甲集", "丙集"]));
  fireEvent.click(button("全部清除"));
  collectionMenu("甲集", "用当前筛选更新");
  await waitFor(() =>
    expect(sent("collections_update").at(-1)).toMatchObject({
      id: 1,
      query: { unrated: false },
    }),
  );
  await screen.findByText("合集已更新");
  collectionMenu("丙集", "删除");
  expect(sent("collections_delete")).toHaveLength(0);
  fireEvent.click(within(screen.getByRole("dialog")).getByText("删除"));
  await waitFor(() => expect(order()).toEqual(["甲集"]));
});

test("打开合集提示失效的标签并保留其余筛选", async () => {
  const { sent } = setup({
    invoke: (name) =>
      name === "collections_list"
        ? [
            {
              id: 2,
              name: "合成集",
              count: 3,
              query: { ...defaultLibraryQuery, status: "ok" },
              tags: [],
              missingTags: ["旧标签"],
              seriesName: null,
            },
          ]
        : undefined,
  });
  fireEvent.click(await screen.findByTitle("合成集"));
  await screen.findByText("合集里的 Tag「旧标签」已不存在，已忽略");
  await waitFor(() =>
    expect(sent("library_query").at(-1)).toMatchObject({
      includeTags: [],
      status: "ok",
    }),
  );
});

test("更新合集返回时不覆盖后来选择的合集", async () => {
  let finish: () => void = () => undefined;
  const pending = new Promise<null>((resolve) => {
    finish = () => resolve(null);
  });
  localStorage.setItem(
    "benzi.ui.libraryQuery",
    JSON.stringify({ unrated: true }),
  );
  setup({
    invoke: (name) => (name === "collections_update" ? pending : undefined),
  });
  await screen.findByText("保存为合集");
  saveCollection("甲集");
  await screen.findByTitle("甲集");
  saveCollection("乙集");
  await screen.findByTitle("乙集");
  collectionMenu("乙集", "用当前筛选更新");
  fireEvent.click(screen.getByTitle("甲集"));
  await act(async () => finish());
  await screen.findByText("合集已更新");
  expect(screen.getByTitle("甲集").getAttribute("aria-current")).toBe("page");
});

test("展开合集才计算数量，资料库变化后刷新", async () => {
  let count = 1;
  let calls = 0;
  let finish: () => void = () => undefined;
  const pending = new Promise<void>((resolve) => {
    finish = resolve;
  });
  localStorage.setItem(
    "benzi.ui.sidebar.groups",
    JSON.stringify({ collections: false }),
  );
  setup({
    invoke(name) {
      if (name === "collections_list") {
        calls++;
        const rows = [
          {
            id: 4,
            name: "新作集",
            count,
            query: defaultLibraryQuery,
            tags: [],
            missingTags: [],
            seriesName: null,
          },
        ];
        return calls === 1 ? rows : pending.then(() => rows);
      }
    },
  });
  expect(calls).toBe(0);
  fireEvent.click(button("展开合集"));
  expect((await screen.findByTitle("新作集")).textContent).toBe("新作集1");
  count = 5;
  await act(async () => {
    await emitMockEvent(EVENTS.libraryChanged, {
      added: [],
      updated: [],
      removed: [],
      reset: true,
    });
  });
  expect((screen.getByTitle("新作集") as HTMLButtonElement).disabled).toBe(
    true,
  );
  await act(async () => finish());
  await waitFor(() =>
    expect(screen.getByTitle("新作集").textContent).toBe("新作集5"),
  );
  expect((screen.getByTitle("新作集") as HTMLButtonElement).disabled).toBe(
    false,
  );
});

test.each([true, false])("批量归入系列，续排 %s", async (autoOrdinal) => {
  const { invoke } = setup();
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  fireEvent.keyDown(grid, { ctrlKey: true, key: "a" });
  fireEvent.click(button("批量归入系列"));
  const toggle =
    screen.getByLabelText<HTMLInputElement>("自动按顺序分配卷号（续排）");
  expect(toggle.getAttribute("aria-checked")).toBe("true");
  if (!autoOrdinal) fireEvent.click(toggle);
  fireEvent.change(screen.getByLabelText("系列名"), {
    target: { value: " 新系列 " },
  });
  fireEvent.click(button("确认归入"));
  await screen.findByText("已将 8 本归入系列「新系列」");
  expect(invoke).toHaveBeenCalledWith("works_add_series", {
    args: { workIds: [1, 2, 3, 4, 5, 6, 7, 8], name: "新系列", autoOrdinal },
  });
  expect(screen.queryByLabelText("系列名")).toBeNull();
});

test("系列页按卷进入并重命名，不修改资料库筛选", async () => {
  const { sent } = setup({
    invoke: (name) => {
      if (name === "series_list")
        return [
          {
            seriesId: 1,
            name: "示例系列",
            workCount: 2,
            coverEditionId: 1,
            coverRev: "abc",
          },
        ];
      if (name === "series_members") return [2, 1];
      if (name === "series_rename") return { seriesId: 1, name: "新名称" };
    },
  });
  const nav = within(screen.getByRole("navigation", { name: "主导航" }));
  fireEvent.click(nav.getByRole("button", { name: "系列" }));
  expect(nav.queryByTitle("示例系列")).toBeNull();
  const book = await screen.findByText("示例系列");
  const seriesCard = book.closest("button")!;
  const cover = seriesCard.querySelector("img")!;
  expect(cover.src).toMatch(/\/cover\/1\?v=abc$/u);
  fireEvent.error(cover);
  expect(within(seriesCard).getByLabelText("封面暂不可用")).toBeTruthy();
  await act(() =>
    emitMockEvent(EVENTS.thumbReady, {
      items: [{ editionId: 1, rev: "def" }],
    }),
  );
  expect(seriesCard.querySelector("img")?.src).toMatch(/\/cover\/1\?v=def$/u);
  const search = screen.getByLabelText("搜索系列");
  fireEvent.change(search, { target: { value: "无匹配" } });
  expect(screen.queryByText("示例系列")).toBeNull();
  fireEvent.change(search, { target: { value: "示例" } });
  fireEvent.contextMenu(screen.getByText("示例系列"));
  fireEvent.click(screen.getByRole("menuitem", { name: "重命名系列" }));
  fireEvent.click(button("取消"));
  fireEvent.click(screen.getByText("示例系列"));
  await screen.findByText(sample(2));
  expect(
    within(screen.getByRole("listbox", { name: "封面墙" }))
      .getAllByRole("option")
      .map((x) => x.id),
  ).toEqual(["work-2", "work-1"]);
  fireEvent.contextMenu(document.querySelector("#work-2")!);
  fireEvent.click(screen.getByRole("menuitem", { name: "作品详情" }));
  await screen.findByRole("region", { name: "作品详情" });
  fireEvent.mouseDown(window, { button: 3 });
  await screen.findByText(sample(2));
  fireEvent.mouseDown(window, { button: 3 });
  expect(screen.getByLabelText("搜索系列")).toBeTruthy();
  fireEvent.click(await screen.findByText("示例系列"));
  await screen.findByText(sample(2));
  fireEvent.click(button("重命名"));
  fireEvent.change(screen.getByLabelText("系列名"), {
    target: { value: "新名称" },
  });
  fireEvent.click(button("保存"));
  await screen.findByText("新名称");
  expect(sent("series_rename")).toEqual([{ seriesId: 1, name: "新名称" }]);
  expect(
    sent<LibraryQuery>("library_query").some((q) => q.seriesId === 1),
  ).toBe(false);
});

test("系列右键换封面、恢复默认与确认解散", async () => {
  let cover = 1;
  let deleted = false;
  const { sent } = setup({
    invoke: (name) => {
      if (name === "series_list")
        return deleted
          ? []
          : [
              {
                seriesId: 7,
                name: "合成书架",
                workCount: 2,
                coverEditionId: cover,
                coverRev: "1",
              },
            ];
      if (name === "series_members") return [1, 2];
      if (name === "series_set_cover") {
        cover = cover === 1 ? 2 : 1;
        return Promise.resolve(null);
      }
      if (name === "series_delete") {
        deleted = true;
        return Promise.resolve(null);
      }
    },
  });
  fireEvent.click(button("系列"));
  const manage = async (name: string) => {
    fireEvent.contextMenu(await screen.findByText("合成书架"));
    fireEvent.click(screen.getByRole("menuitem", { name }));
  };
  await manage("更换封面");
  fireEvent.click(await screen.findByText(sample(2)));
  await waitFor(() =>
    expect(sent("series_set_cover")).toEqual([{ seriesId: 7, editionId: 2 }]),
  );
  await waitFor(() =>
    expect(
      document.querySelector<HTMLImageElement>(".series-book img")?.src,
    ).toContain("/cover/2?"),
  );
  await manage("更换封面");
  fireEvent.click(button("恢复默认"));
  await waitFor(() =>
    expect(sent("series_set_cover").at(-1)).toEqual({
      seriesId: 7,
      editionId: null,
    }),
  );
  await waitFor(() =>
    expect(
      document.querySelector<HTMLImageElement>(".series-book img")?.src,
    ).toContain("/cover/1?"),
  );
  await manage("删除系列");
  expect(sent("series_delete")).toHaveLength(0);
  fireEvent.click(button("确认删除"));
  await waitFor(() => expect(sent("series_delete")).toEqual([{ seriesId: 7 }]));
  await screen.findByText("暂无系列");
});

test("系列成员多选移出、设封面与详情内解散", async () => {
  let members = [1, 2, 3];
  let failed = false;
  const { sent } = setup({
    invoke: (name, payload) => {
      if (name === "series_list")
        return members.length
          ? [{ seriesId: 7, name: "合成书架", workCount: members.length }]
          : [];
      if (name === "series_members") return members;
      if (name === "work_remove_series") {
        const { workId } = (payload as { args: { workId: number } }).args;
        if (workId === 2 && !failed) {
          failed = true;
          return Promise.reject({ code: "internal", message: "合成错误" });
        }
        members = members.filter((id) => id !== workId);
        return Promise.resolve(null);
      }
      if (name === "series_delete") members = [];
      if (["series_set_cover", "series_delete"].includes(name))
        return Promise.resolve(null);
    },
  });
  fireEvent.click(button("系列"));
  fireEvent.click(await screen.findByText("合成书架"));
  await screen.findByText(sample(1));
  fireEvent.contextMenu(screen.getByText(sample(3)));
  fireEvent.click(screen.getByRole("menuitem", { name: "设为系列封面" }));
  await waitFor(() =>
    expect(sent("series_set_cover")).toEqual([{ seriesId: 7, editionId: 3 }]),
  );
  fireEvent.click(button("多选"));
  for (const id of [1, 2]) fireEvent.click(screen.getByText(sample(id)));
  fireEvent.contextMenu(screen.getByText(sample(1)));
  fireEvent.click(screen.getByRole("menuitem", { name: "移出系列" }));
  await waitFor(() =>
    expect(sent("work_remove_series")).toEqual([
      { seriesId: 7, workId: 1 },
      { seriesId: 7, workId: 2 },
    ]),
  );
  await waitFor(() => expect(screen.queryByText(sample(1))).toBeNull());
  fireEvent.contextMenu(await screen.findByText(sample(2)));
  fireEvent.click(screen.getByRole("menuitem", { name: "移出系列" }));
  await waitFor(() => expect(screen.queryByText(sample(2))).toBeNull());
  expect(sent("work_remove_series").at(-1)).toEqual({ seriesId: 7, workId: 2 });
  fireEvent.click(button("更多"));
  fireEvent.click(screen.getByRole("menuitem", { name: "删除系列" }));
  fireEvent.click(button("确认删除"));
  await screen.findByLabelText("搜索系列");
  fireEvent.mouseDown(window, { button: 3 });
  await screen.findByRole("combobox", { name: "搜索作品" });
});

test("系列页评分进行中关闭、切换作品和滚动时正确处理浮层", async () => {
  let finish: (() => void) | undefined;
  const { sent } = setup({
    invoke: (name) => {
      if (name === "series_list")
        return [{ seriesId: 1, name: "示例系列", workCount: 2 }];
      if (name === "series_members") return [2, 1];
      if (name === "work_set_rating")
        return new Promise((resolve) => {
          finish = () => resolve(null);
        });
    },
  });
  fireEvent.click(button("系列"));
  fireEvent.click(await screen.findByText("示例系列"));
  await screen.findByText(sample(2));
  let grid = screen.getByRole("listbox", { name: "封面墙" });
  let triggers = within(grid).getAllByRole("button", { name: "快捷评分" });
  fireEvent.click(triggers[0]);
  fireEvent.keyDown(button("1 颗心"), { key: "End" });
  fireEvent.keyDown(document, { key: "Escape" });
  fireEvent.click(triggers[0]);
  expect(screen.queryByRole("group", { name: "快捷评分" })).toBeNull();
  expect(sent("work_set_rating")).toEqual([{ workId: 2, rating: 10 }]);

  fireEvent.click(button("返回"));
  fireEvent.click(await screen.findByText("示例系列"));
  await screen.findByText(sample(2));
  grid = screen.getByRole("listbox", { name: "封面墙" });
  triggers = within(grid).getAllByRole("button", { name: "快捷评分" });
  fireEvent.click(triggers[0]);
  expect(screen.queryByRole("group", { name: "快捷评分" })).toBeNull();

  fireEvent.click(triggers[1]);
  expect(triggers[1].getAttribute("aria-expanded")).toBe("true");
  await act(async () => finish?.());
  expect(triggers[1].getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByRole("group", { name: "快捷评分" })).toBeTruthy();
  fireEvent.scroll(grid);
  expect(screen.queryByRole("group", { name: "快捷评分" })).toBeNull();
});

test("归入系列弹窗在选中作品变化后关闭且不会自行重开", async () => {
  mockIPC(createLibraryMock(8, lifetime.signal));
  const clear = vi.fn();
  let finish = () => {};
  const pending = new Promise<
    Awaited<ReturnType<typeof commands.libraryCards>>
  >((resolve) => {
    finish = () => resolve([]);
  });
  const cards = vi.spyOn(commands, "libraryCards").mockReturnValue(pending);
  const { rerender } = render(
    <BatchActions
      workIds={Array.from({ length: 201 }, (_, i) => i + 1)}
      refresh={0}
      clear={clear}
    />,
  );
  fireEvent.click(button("批量归入系列"));
  expect(screen.getByRole("dialog", { name: "归入系列" })).toBeTruthy();
  await act(async () => {
    rerender(<BatchActions workIds={[]} refresh={1} clear={clear} />);
  });
  await act(async () => finish());
  expect(cards).toHaveBeenCalledTimes(1);
  rerender(<BatchActions workIds={[3]} refresh={1} clear={clear} />);
  expect(screen.queryByRole("dialog", { name: "归入系列" })).toBeNull();
  fireEvent.click(button("批量归入系列"));
  expect(screen.getByRole("heading", { name: "归入系列 · 1 本" })).toBeTruthy();
});

test.each(["false", "true"] as const)(
  "全局 filterBarOpen=%s 时从摘要抽屉与详情页元数据区/标签区点作者默认收起筛选栏且不篡改全局偏好",
  async (initialPref) => {
    localStorage.setItem("benzi.ui.filterBarOpen", initialPref);
    const { sent } = setup();
    const filterButton = () => button(/^筛选/);
    expect(filterButton().getAttribute("aria-expanded")).toBe(initialPref);

    // 1. 摘要抽屉点击作者标签
    fireEvent.click(await screen.findByText(sample(1)));
    const drawer = within(
      await screen.findByRole("dialog", { name: "作品摘要" }),
    );
    fireEvent.click(drawer.getByRole("button", { name: "筛选 Tag 示例作者" }));
    expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
    expect(screen.queryByRole("region", { name: "筛选条件" })).toBeNull();
    expect(filterButton().getAttribute("aria-expanded")).toBe("false");
    expect(
      screen.getByRole("button", { name: "移除条件 包含 作者：示例作者" }),
    ).toBeTruthy();
    expect(localStorage.getItem("benzi.ui.filterBarOpen")).toBe(initialPref);
    await waitFor(() =>
      expect(sent<LibraryQuery>("library_query").at(-1)?.includeTags).toEqual([
        1,
      ]),
    );

    // 鼠标侧键后退回到原资料库，原筛选栏状态按全局偏好恢复；前进再次收起
    fireEvent.mouseDown(window, { button: 3 });
    expect(filterButton().getAttribute("aria-expanded")).toBe(initialPref);
    if (initialPref === "true") {
      expect(screen.getByRole("region", { name: "筛选条件" })).toBeTruthy();
    } else {
      expect(screen.queryByRole("region", { name: "筛选条件" })).toBeNull();
    }
    fireEvent.mouseDown(window, { button: 4 });
    expect(filterButton().getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("region", { name: "筛选条件" })).toBeNull();
    expect(localStorage.getItem("benzi.ui.filterBarOpen")).toBe(initialPref);

    // 2. 详情页元数据区点击作者按钮
    fireEvent.click(await screen.findByText(sample(1)));
    fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
    const detailMeta = within(
      await screen.findByRole("region", { name: "作品详情" }),
    );
    fireEvent.click(detailMeta.getByRole("button", { name: "示例作者" }));
    expect(screen.queryByRole("region", { name: "作品详情" })).toBeNull();
    expect(screen.queryByRole("region", { name: "筛选条件" })).toBeNull();
    expect(filterButton().getAttribute("aria-expanded")).toBe("false");
    expect(
      screen.getByRole("button", { name: "移除条件 包含 作者：示例作者" }),
    ).toBeTruthy();
    expect(localStorage.getItem("benzi.ui.filterBarOpen")).toBe(initialPref);

    // 手动点击「筛选」可正常展开筛选栏
    fireEvent.click(filterButton());
    expect(filterButton().getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("region", { name: "筛选条件" })).toBeTruthy();
    if (initialPref === "false") {
      fireEvent.click(filterButton());
      expect(localStorage.getItem("benzi.ui.filterBarOpen")).toBe("false");
    }

    // 3. 详情页标签区点击作者标签，切换主页再回资料库仍保持原全局偏好
    fireEvent.click(await screen.findByText(sample(1)));
    fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
    const detailTags = within(
      await screen.findByRole("region", { name: "作品详情" }),
    );
    fireEvent.click(
      detailTags.getByRole("button", { name: "筛选 Tag 示例作者" }),
    );
    expect(screen.queryByRole("region", { name: "筛选条件" })).toBeNull();
    expect(filterButton().getAttribute("aria-expanded")).toBe("false");
    expect(localStorage.getItem("benzi.ui.filterBarOpen")).toBe(initialPref);

    fireEvent.click(button("主页"));
    fireEvent.click(button("资料库"));
    expect(filterButton().getAttribute("aria-expanded")).toBe(initialPref);
    expect(localStorage.getItem("benzi.ui.filterBarOpen")).toBe(initialPref);
  },
);

test("点普通标签、系列与统计页标签仍保持默认展开筛选栏", async () => {
  localStorage.setItem("benzi.ui.filterBarOpen", "false");
  setup({
    invoke: (name) =>
      name === "stats_overview"
        ? {
            works: 8,
            editions: 8,
            pages: 80,
            bytes: 1024,
            missingEditions: 0,
            formats: [],
            ratings: [],
            tags: [
              {
                namespace: "author",
                total: 1,
                top: [{ tag: author, count: 8 }],
              },
            ],
            addedByMonth: [],
            reading: {
              totalMs: 0,
              sessions: 0,
              pagesTurned: 0,
              days: [],
              topWorks: [],
            },
          }
        : undefined,
  });
  const filterButton = () => button(/^筛选/);

  // 1. 摘要抽屉点击非作者标签（属性）-> 展开筛选栏
  fireEvent.click(await screen.findByText(sample(1)));
  const drawer = within(
    await screen.findByRole("dialog", { name: "作品摘要" }),
  );
  fireEvent.click(drawer.getByRole("button", { name: "筛选 Tag 示例属性" }));
  expect(filterButton().getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByRole("region", { name: "筛选条件" })).toBeTruthy();
  expect(localStorage.getItem("benzi.ui.filterBarOpen")).toBe("true");

  // 2. 详情页点击非作者标签（属性）-> 展开筛选栏
  fireEvent.click(filterButton());
  expect(filterButton().getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(await screen.findByText(sample(1)));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  const detail = within(
    await screen.findByRole("region", { name: "作品详情" }),
  );
  fireEvent.click(detail.getByRole("button", { name: "筛选 Tag 示例属性" }));
  expect(filterButton().getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByRole("region", { name: "筛选条件" })).toBeTruthy();

  // 3. 详情页点击系列 -> 展开筛选栏
  fireEvent.click(filterButton());
  expect(filterButton().getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(await screen.findByText(sample(1)));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  const detailForSeries = within(
    await screen.findByRole("region", { name: "作品详情" }),
  );
  fireEvent.click(
    await detailForSeries.findByRole("button", { name: "示例系列" }),
  );
  expect(filterButton().getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByRole("region", { name: "筛选条件" })).toBeTruthy();

  // 4. 统计页点击热门标签（含作者）-> 保持原展开行为
  fireEvent.click(filterButton());
  expect(filterButton().getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(button("数据统计"));
  fireEvent.click(await screen.findByRole("button", { name: /示例作者/ }));
  expect(filterButton().getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByRole("region", { name: "筛选条件" })).toBeTruthy();
  expect(localStorage.getItem("benzi.ui.filterBarOpen")).toBe("true");
});

test("书架批量入口带入选择，预览不创建任务", async () => {
  const { sent } = setup({ count: 4 });
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  fireEvent.keyDown(grid, { ctrlKey: true, key: "a" });
  fireEvent.click(button("自动打 Tag"));
  fireEvent.click(
    await screen.findByRole("switch", { name: "启用本地元数据" }),
  );
  fireEvent.click(await screen.findByRole("button", { name: "检查并预览" }));
  await screen.findByText(/抽样预览 ·/);
  expect(sent("local_import_discover")).toEqual([
    expect.objectContaining({ workIds: [1, 2, 3, 4], rootId: null }),
  ]);
  expect(sent("local_import_execute")).toEqual([]);
});

function tagChanged(from: TagDto, to: TagDto) {
  fireEvent(
    window,
    new CustomEvent("benzi:tag-changed", { detail: { from, to } }),
  );
}

test("详情改名或合并后，前进后退与持久化使用新名称和目标编号", async () => {
  localStorage.setItem(
    "benzi.ui.libraryQuery",
    JSON.stringify({ includeTags: [1], sort: "title" }),
  );
  const { sent } = setup();
  await screen.findByRole("button", { name: "移除条件 包含 作者：示例作者" });
  fireEvent.click(await screen.findByText(sample(1)));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  await screen.findByRole("region", { name: "作品详情" });
  const renamed: TagDto = { ...author, name: "新作者" };
  tagChanged(author, renamed);
  await waitFor(() =>
    expect(
      JSON.parse(localStorage.getItem("benzi.ui.libraryTagLabels")!),
    ).toEqual([renamed]),
  );
  fireEvent.mouseDown(window, { button: 3 });
  await screen.findByRole("button", { name: "移除条件 包含 作者：新作者" });
  const merged: TagDto = {
    ...author,
    id: 3,
    namespace: "circle",
    name: "新社团",
  };
  tagChanged(renamed, merged);
  await screen.findByRole("button", { name: "移除条件 包含 社团：新社团" });
  fireEvent.mouseDown(window, { button: 4 });
  await screen.findByRole("region", { name: "作品详情" });
  await waitFor(() =>
    expect(
      JSON.parse(localStorage.getItem("benzi.ui.libraryQuery")!),
    ).toMatchObject({ includeTags: [3], sort: "title" }),
  );
  fireEvent.mouseDown(window, { button: 3 });
  await screen.findByRole("button", { name: "移除条件 包含 社团：新社团" });
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)).toMatchObject({
      includeTags: [3],
      excludeTags: [],
      sort: "title",
    }),
  );
  expect(
    JSON.parse(localStorage.getItem("benzi.ui.libraryTagLabels")!),
  ).toEqual([merged]);
});

test.each([
  { includeTags: [], excludeTags: [1], included: [], excluded: [3] },
  { includeTags: [1, 3], excludeTags: [], included: [3], excluded: [] },
  { includeTags: [], excludeTags: [3, 1], included: [], excluded: [3] },
  { includeTags: [3], excludeTags: [1], included: [3], excluded: [] },
  { includeTags: [1], excludeTags: [3], included: [3], excluded: [] },
])(
  "合并去重，包含 $includeTags 排除 $excludeTags，保持无关条件",
  async ({ includeTags, excludeTags, included, excluded }) => {
    localStorage.setItem(
      "benzi.ui.libraryQuery",
      JSON.stringify({ includeTags, excludeTags, formats: ["zip"] }),
    );
    const { sent } = setup();
    await screen.findByRole("button", { name: /移除条件 .*作者：示例作者/ });
    const merged = { ...author, id: 3, name: "合并后" };
    tagChanged(author, merged);
    await screen.findByRole("button", { name: /移除条件 .*作者：合并后/ });
    await waitFor(() =>
      expect(sent<LibraryQuery>("library_query").at(-1)).toMatchObject({
        includeTags: included,
        excludeTags: excluded,
        formats: ["zip"],
      }),
    );
    expect(
      JSON.parse(localStorage.getItem("benzi.ui.libraryTagLabels")!),
    ).toEqual([merged]);
  },
);
