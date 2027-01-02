import * as desktop from "../../ipc/desktop";
import { samplePrefix, sampleLibrary, sampleQuery } from "../../mocks/desktop";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { displayDate } from "../../components/displays";
import { App } from "../../App";
import { activeConditions, ActiveFilters } from "./ActiveFilters";
import { BatchActions } from "./BatchActions";
import { LibrarySearch } from "./LibrarySearch";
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
import { useLibraryFilters } from "./useLibraryFilters";
import {
  readScene,
  useLibraryScene,
  withDeparture,
} from "../../state/departure";
import {
  defaultLibraryQuery,
  resetUiPrefs,
  writeUiPref,
} from "../../state/uiPrefs";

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

  expect(within(bar).queryByRole("combobox", { name: "筛选 Tag" })).toBeNull();
  fireEvent.change(search(), { target: { value: "个人：待" } });
  fireEvent.click(
    await screen.findByRole("button", { name: "包含 个人：待读" }),
  );
  expect(sent("search_assist").at(-1)).toMatchObject({ text: "personal:待" });
  await queryIs({ includeTags: [3], text: null });

  expect(button(/^筛选/).textContent).toBe("筛选7");
  fireEvent.change(search(), { target: { value: "示例" } });
  await queryIs({ text: "示例" });
  fireEvent.click(button("删除全部"));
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
  expect(screen.queryByText(/空格分隔关键词/u)).toBeNull();
  fireEvent.click(button("搜索语法"));
  expect(screen.getByText(/空格分隔关键词/u)).toBeTruthy();
  fireEvent.click(button("搜索语法"));
  expect(screen.queryByText(/空格分隔关键词/u)).toBeNull();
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

test("末词补全仅转换引号外的中文分类，作品查询始终保留原文", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const { sent } = setup();
  await advance(0);
  const initial = sent("library_query").length;
  const pairs = [
    ['"作者：示"', '"作者：示"'],
    ['000 -"内容:示 例"', '000 -"内容:示 例"'],
    ['"前 词"　-"作者：示 例', '"前 词"　-"作者：示 例'],
    ['"作者:示"：例', '"作者:示"：例'],
    ['作"者：示"例', '作"者：示"例'],
    ['属性："主：示 例"', 'attribute:"主：示 例"'],
    ['"属性":示例', "attribute:示例"],
    ['作者："示 例', 'author:"示 例'],
    ['"甲 乙"　前词  -角色:"示:例 词"', '"甲 乙"　前词  -character:"示:例 词"'],
    ["作者：示 内容：", "作者：示 content:"],
    ["作者：示　", "作者：示　"],
    ["\uFEFF作者：示", "\uFEFF作者：示"],
    ["作者\uFEFF:示", "作者\uFEFF:示"],
    ['tag:"作者：示"', 'tag:"作者：示"'],
    ['title:"作者：示 例"', 'title:"作者：示 例"'],
    ['-series:"作者:示"', '-series:"作者:示"'],
    ['-AUTHOR："示 例"', '-AUTHOR："示 例"'],
  ];
  for (const [value] of pairs) {
    fireEvent.change(search(), { target: { value } });
    await advance(210);
  }
  expect(
    sent<LibraryQuery>("library_query")
      .slice(initial)
      .map((q) => q.text),
  ).toEqual(pairs.map(([value]) => value));
  expect(sent("search_assist")).toEqual(
    pairs.flatMap(([value, text]) =>
      value === text
        ? [{ text, limit: 8 }]
        : [
            { text: value, limit: 8 },
            { text, limit: 8 },
          ],
    ),
  );
});

test("末词补全保留引号前词和排除符，组合结束后才可选择或叠加", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const tag = { ...author, name: "示 例" };
  const { sent } = setup({
    invoke: (name) =>
      name === "search_assist"
        ? {
            suggestions: [{ tag, matchedAlias: null, workCount: 3 }],
            related: [],
          }
        : undefined,
  });
  await advance(0);
  const input = search();
  const before = '"作者：示 例"  000';
  const draft = before + '　-作者："示 例"';
  fireEvent.focus(input);
  fireEvent.compositionStart(input);
  fireEvent.change(input, { target: { value: before + '　-作者："shi' } });
  fireEvent.keyDown(input, { key: "Enter", isComposing: true });
  await advance(250);
  expect(sent("search_assist")).toEqual([]);
  fireEvent.compositionEnd(input, { target: { value: draft } });
  await advance(210);
  const completed = before + '　-author:"示 例"';
  expect(sent("search_assist")).toEqual([
    { text: draft, limit: 8 },
    { text: completed, limit: 8 },
  ]);
  expect(sent("library_query").at(-1)).toMatchObject({ text: draft });
  fireEvent.click(screen.getByRole("option", { name: /^示 例/ }));
  await advance(210);
  expect(input).toHaveProperty("value", completed);
  expect(sent("library_query").at(-1)).toMatchObject({ text: completed });

  fireEvent.change(input, { target: { value: before + ' -"作者：示 例"' } });
  await advance(210);
  expect(sent("search_assist").at(-1)).toEqual({
    text: before + ' -"作者：示 例"',
    limit: 8,
  });
  fireEvent.click(button("排除 作者：示 例"));
  await advance(210);
  expect(sent("library_query").at(-1)).toMatchObject({
    text: before,
    excludeTags: [1],
    includeTags: [],
  });
  fireEvent.click(input);
  fireEvent.click(button("叠加 Tag"));
  fireEvent.change(input, { target: { value: "作者：示 例" } });
  await advance(210);
  expect(sent("search_assist").at(-1)).toEqual({
    text: 'author:"示 例"',
    limit: 8,
  });
  fireEvent.keyDown(input, { key: "ArrowDown" });
  fireEvent.keyDown(input, { key: "Enter" });
  await advance(210);
  expect(input).toHaveProperty("value", before);
  expect(sent("library_query").at(-1)).toMatchObject({
    text: before,
    excludeTags: [],
    includeTags: [1],
  });
});

test("末词补全展开提示只取原文，译文只提供候选，切模式及同文叠加不重复读取", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const raw = "安静 作者：青枝";
  const translated = "安静 author:青枝";
  const { sent } = setup();
  const spy = vi
    .spyOn(commands, "searchAssist")
    .mockImplementation(async ({ text }) => {
      const original = text === raw;
      const tag = { ...author, name: original ? "原文候选" : "白山" };
      return {
        suggestions: [{ tag, matchedAlias: null, workCount: 1 }],
        related: original ? ["夜读"] : ["夜读", "白山"],
      };
    });
  await advance(0);
  const input = search();
  const start = sent("library_query").length;
  fireEvent.change(input, { target: { value: raw } });
  await advance(149);
  expect(spy).not.toHaveBeenCalled();
  await advance(61);
  expect(screen.getByText("已包括：夜读")).toBeTruthy();
  expect(button("包含 作者：白山")).toBeTruthy();
  expect(screen.queryByText("原文候选")).toBeNull();
  expect(sent("library_query").slice(start)).toEqual([
    expect.objectContaining({ text: raw, expandAliases: true }),
  ]);
  fireEvent.click(button("只搜原词"));
  await advance(220);
  expect(screen.queryByText(/已包括/u)).toBeNull();
  fireEvent.click(button("默认搜索"));
  await advance(220);
  expect(screen.getByText("已包括：夜读")).toBeTruthy();
  expect(spy.mock.calls.map(([args]) => args)).toEqual([
    { text: raw, limit: 8 },
    { text: translated, limit: 8 },
  ]);
  fireEvent.change(input, { target: { value: "作者：青枝" } });
  await advance(210);
  fireEvent.click(button("叠加 Tag"));
  fireEvent.change(input, { target: { value: "作者：青枝" } });
  await advance(210);
  expect(button("排除 作者：白山")).toBeTruthy();
  expect(screen.queryByText(/已包括/u)).toBeNull();
  expect(spy.mock.calls.slice(2).map(([args]) => args.text)).toEqual([
    "作者：青枝",
    "author:青枝",
  ]);
});

test("末词补全的叠加按整名查找，保留引号、空白和限定范围", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const quoted = { ...author, id: 3, name: '甲"乙' };
  const { sent } = setup({
    invoke(name, payload) {
      if (name !== "search_assist") return;
      const { text } = (payload as { args: { text: string } }).args;
      const tag =
        text === "author:甲＂乙" ? quoted : { ...author, id: 4, name: "甲乙" };
      return {
        suggestions: [{ tag, matchedAlias: null, workCount: 1 }],
        related: [],
      };
    },
  });
  await advance(0);
  const input = search();
  fireEvent.change(input, { target: { value: 'title:"前 词"' } });
  await advance(210);
  const start = sent("library_query").length;
  const assists = sent("search_assist").length;
  fireEvent.click(button("叠加 Tag"));
  const pairs = [
    ['"书"', "tag:＂书＂"],
    ['笔"记 集', 'tag:"笔＂记 集"'],
    ["作者：甲\u0085乙", 'author:"甲\u0085乙"'],
    ["甲\u0085-乙", 'tag:"甲\u0085-乙"'],
    ['作者:"点:甲"', 'author:"＂点:甲＂"'],
    ["-续篇", "tag:-续篇"],
    ['作者：甲"乙', "author:甲＂乙"],
  ];
  for (const [value] of pairs) {
    fireEvent.change(input, { target: { value } });
    await advance(210);
    expect(input).toHaveProperty("value", value);
  }
  expect(sent("search_assist").slice(assists)).toEqual(
    pairs.map(([, text]) => ({ text, limit: 8 })),
  );
  expect(sent("library_query")).toHaveLength(start);
  fireEvent.keyDown(input, { key: "ArrowDown" });
  fireEvent.keyDown(input, { key: "Enter" });
  await advance(210);
  expect(sent("library_query").slice(start)).toEqual([
    expect.objectContaining({
      text: 'title:"前 词"',
      includeTags: [3],
      excludeTags: [],
    }),
  ]);
});

test.each(["作者：示", "author:示", ""])(
  "末词补全取消同串叠加 %j 后不继承键盘选择，重选才可回填",
  async (temporary) => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const { sent } = setup();
    await advance(0);
    const input = search();
    fireEvent.change(input, { target: { value: "作者：示" } });
    await advance(210);
    fireEvent.click(button("只搜原词"));
    await advance(210);
    const initial = sent("library_query").length;
    const count = sent("search_assist").length;
    const select = () => {
      fireEvent.keyDown(input, { key: "ArrowDown" });
      expect(input.getAttribute("aria-activedescendant")).toBeTruthy();
    };
    if (!temporary) select();
    fireEvent.click(button("叠加 Tag"));
    if (temporary) {
      fireEvent.change(input, { target: { value: temporary } });
      await advance(210);
      select();
    }
    fireEvent.click(button("取消"));
    expect(input.getAttribute("aria-activedescendant")).toBeNull();
    fireEvent.keyDown(input, { key: "Enter" });
    await advance(210);
    expect(input).toHaveProperty("value", "作者：示");
    expect(sent("library_query")).toHaveLength(initial);
    expect(sent("search_assist")).toHaveLength(count);
    fireEvent.click(input);
    expect(button("只搜原词").getAttribute("aria-pressed")).toBe("true");
    select();
    fireEvent.keyDown(input, { key: "Enter" });
    expect(input).toHaveProperty("value", "author:示例作者");
  },
);

test("末词补全同一译文切换原文，过期展开提示不能覆盖当前原文或重置键盘选择", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const first = "作者：青枝";
  const next = "作者:青枝";
  const { sent } = setup();
  let finish: (value: SearchAssist) => void = () => undefined;
  const slow = new Promise<SearchAssist>((resolve) => {
    finish = resolve;
  });
  const spy = vi
    .spyOn(commands, "searchAssist")
    .mockImplementation(async ({ text }) => {
      if (text === first) return slow;
      if (text === next) return { suggestions: [], related: ["当前原文"] };
      return {
        suggestions: [{ tag: author, matchedAlias: null, workCount: 1 }],
        related: ["仅译文"],
      };
    });
  await advance(0);
  const input = search();
  fireEvent.change(input, { target: { value: first } });
  await advance(210);
  expect(screen.queryByText(/已包括/u)).toBeNull();
  fireEvent.change(input, { target: { value: next } });
  await advance(210);
  fireEvent.keyDown(input, { key: "ArrowDown" });
  await act(async () => finish({ suggestions: [], related: ["过期"] }));
  expect(screen.getByText("已包括：当前原文")).toBeTruthy();
  expect(spy.mock.calls.map(([args]) => args.text)).toEqual([
    first,
    "author:青枝",
    next,
  ]);
  fireEvent.keyDown(input, { key: "Enter" });
  await advance(210);
  expect(sent("library_query").at(-1)).toMatchObject({
    text: "author:示例作者",
  });
});

test.each(["原文", "译文"])(
  "末词补全展开提示与补全分开处理%s失败，刷新后恢复",
  async (failed) => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const raw = "安静 作者:青枝";
    let retry = false;
    const spy = vi
      .spyOn(commands, "searchAssist")
      .mockImplementation(async ({ text }) => {
        const original = text === raw;
        if (!retry && original === (failed === "原文"))
          throw {
            code: "library_offline",
            message: "补全连接中断",
            retryable: true,
            detail: null,
          } satisfies IpcError;
        return {
          suggestions: original
            ? []
            : [{ tag: author, matchedAlias: null, workCount: 1 }],
          related: original ? ["夜读"] : ["白山"],
        };
      });
    const field = (refresh: number) => (
      <LibrarySearch
        value={raw}
        refresh={refresh}
        defaultExpand
        onChange={vi.fn()}
        setOverride={vi.fn()}
      />
    );
    const { rerender } = render(field(0));
    fireEvent.focus(search());
    await advance(210);
    expect(!!screen.queryByText("已包括：夜读")).toBe(failed === "译文");
    expect(!!screen.queryByRole("option")).toBe(failed === "原文");
    expect(screen.queryByText(/已包括：白山/u)).toBeNull();
    retry = true;
    rerender(field(1));
    await advance(210);
    expect(screen.getByText("已包括：夜读")).toBeTruthy();
    expect(screen.getByRole("option")).toBeTruthy();
    expect(spy).toHaveBeenCalledTimes(4);
  },
);

test.each([
  ["\u0085", "000", true],
  ["\u0085 　", "000", true],
  ["\ufeff", "", false],
  ["\ufeff\u00a0", "000\ufeff", true],
  ["\u200b", "", false],
])(
  "末词补全精确排除按检索器分隔符 %j 保留前词和模式",
  async (space, retained, translated) => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const { sent } = setup({
      invoke: (name) =>
        name === "search_assist"
          ? {
              suggestions: [{ tag: author, matchedAlias: null, workCount: 1 }],
              related: [],
            }
          : undefined,
    });
    const base = 'title:"作品\u0085甲"';
    const prefix = base + "  000" + space;
    const text = prefix + "-作者：示";
    const kept = retained ? base + "  " + retained : base;
    await advance(0);
    const input = search();
    fireEvent.change(input, { target: { value: kept } });
    await advance(210);
    fireEvent.click(button("只搜原词"));
    fireEvent.change(input, { target: { value: text } });
    await advance(210);
    expect(sent("search_assist").at(-1)).toEqual({
      text: translated ? prefix + "-author:示" : text,
      limit: 8,
    });
    fireEvent.click(button("排除 作者：示例作者"));
    await advance(210);
    expect(input).toHaveProperty("value", kept);
    expect(sent("library_query").at(-1)).toMatchObject({
      text: kept,
      expandAliases: false,
      excludeTags: [1],
    });
    fireEvent.mouseDown(window, { button: 3 });
    await advance(210);
    expect(sent("library_query").at(-1)).toMatchObject({
      text: kept,
      expandAliases: false,
      excludeTags: [],
    });
  },
);

test("末词补全只搜原词时不查展开提示，选取带分隔符的标签保留完整名称", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const tag = { ...author, name: "甲\u0085乙" };
  const spy = vi.spyOn(commands, "searchAssist").mockResolvedValue({
    suggestions: [{ tag, matchedAlias: null, workCount: 1 }],
    related: ["白山"],
  });
  const change = vi.fn();
  render(
    <LibrarySearch
      value={"前词\u0085-作者：甲"}
      onChange={change}
      defaultExpand={false}
      setOverride={vi.fn()}
    />,
  );
  const input = search();
  fireEvent.focus(input);
  await advance(210);
  expect(spy.mock.calls).toEqual([
    [{ text: "前词\u0085-author:甲", limit: 8 }],
  ]);
  expect(screen.queryByText(/已包括/u)).toBeNull();
  fireEvent.keyDown(input, { key: "ArrowDown" });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(change).toHaveBeenCalledWith('前词\u0085-author:"甲\u0085乙"');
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
  localStorage.setItem(samplePrefix + "filterBarOpen", "true");
  localStorage.setItem(
    samplePrefix + "libraryQuery",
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
  expect(localStorage.getItem(samplePrefix + "filterBarOpen")).toBe("false");
  const saved = JSON.parse(
    localStorage.getItem(samplePrefix + "libraryQuery") ?? "{}",
  ) as LibraryQuery;
  expect(saved).not.toHaveProperty("randomSeed");
  expect(saved.includeTags).toEqual([1]);
  expect(screen.queryByRole("alert")).toBeNull();
});

test("恢复时仅移除已删除的系列条件", async () => {
  localStorage.setItem(
    samplePrefix + "libraryQuery",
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
  const { invoke, sent } = setup();
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  fireEvent.keyDown(grid, { ctrlKey: true, key: "a" });
  const workIds = [1, 2, 3, 4, 5, 6, 7, 8];
  fireEvent.click(button("批量加 Tag"));
  const input = screen.getByRole("combobox", { name: "Tag 名称" });
  fireEvent.change(input, { target: { value: "personal:批测" } });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(sent("works_add_tag")).toEqual([]);
  fireEvent.click(button("新建 Tag"));
  await waitFor(() =>
    expect(screen.getByRole("button", { name: /确认新建/u })).toHaveProperty(
      "disabled",
      false,
    ),
  );
  fireEvent.click(screen.getByRole("button", { name: /确认新建/u }));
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
  localStorage.setItem(samplePrefix + "search.expandIp", "false");
  localStorage.setItem(samplePrefix + "filterBarOpen", "true");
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
  expect(
    within(all).getAllByRole("option", { name: /· 作者/u })[0],
  ).toBeTruthy();
  expect(
    within(all).getAllByRole("option", { name: /· 属性/u })[0],
  ).toBeTruthy();
  fireEvent.change(input, { target: { value: "个人:待" } });
  await drawer.findByRole("option", { name: /待读 · 个人/u });
  fireEvent.keyDown(input, { key: "ArrowDown" });
  fireEvent.keyDown(input, { key: "Enter" });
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

test("详情删除独立，点标签叠加条件，点系列切换范围并保留排序", async () => {
  localStorage.setItem(
    samplePrefix + "libraryQuery",
    JSON.stringify({
      ...defaultLibraryQuery,
      text: "00001",
      formats: ["zip"],
      sort: "title",
    }),
  );
  const { sent } = setup();
  fireEvent.click(button("Tag 管理"));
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
      text: "00001",
      formats: ["zip"],
      includeTags: [1],
    }),
  );
  expect(search()).toHaveProperty("value", "00001");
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

test("仅待确认页签显示数量，文件夹折叠保留选中状态", async () => {
  setup();
  const nav = within(screen.getByRole("navigation", { name: "主导航" }));
  const tags = await nav.findByRole("button", { name: "Tag 管理" });
  const group = nav.getByRole("button", { name: "文件夹" });
  expect(group.getAttribute("aria-expanded")).toBe("false");
  expect(nav.queryByRole("button", { name: "根目录" })).toBeNull();
  fireEvent.click(group);
  expect(group.getAttribute("aria-expanded")).toBe("true");
  expect(
    nav.getAllByRole("button").map((el) => el.textContent?.replace(/\d+/g, "")),
  ).toEqual([
    "主页",
    "资料库",
    "阅读历史",
    "系列",
    "合集",
    "收藏",
    "Tag 管理",
    "文件夹",
    "根目录",
    "文件夹含义",
    "数据统计",
    "重复作品",
  ]);
  fireEvent.click(tags);
  expect(tags.getAttribute("aria-current")).toBe("page");
  expect(await screen.findByRole("button", { name: "待确认 4" })).toBeTruthy();
  expect(tags.textContent).toBe("Tag 管理");
  expect(tags.getAttribute("aria-description")).toBeNull();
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
  fireEvent.click(button("文件夹"));
  fireEvent.click(button("根目录"));
  const labels = await screen.findAllByText("索引副本");
  expect(labels.map((label) => label.nextElementSibling?.textContent)).toEqual([
    displayDate(now - 1800000),
    "—",
  ]);
});

test("没有合集操作时仍能删除全部，保留随机排序、方向和种子", () => {
  const order = { sort: "random" as const, descending: false, randomSeed: 75 };
  const query = {
    ...defaultLibraryQuery,
    ...order,
    includeTags: [1],
    text: "合成搜索",
  };
  const update = vi.fn();
  render(
    <ActiveFilters
      query={query}
      conditions={activeConditions(query, [author], undefined, undefined)}
      update={update}
      open={vi.fn()}
    />,
  );
  fireEvent.click(button("移除条件 搜索：合成搜索"));
  expect(update).toHaveBeenCalledExactlyOnceWith({ text: null });
  update.mockClear();
  fireEvent.click(button("删除全部"));
  expect(update).toHaveBeenCalledExactlyOnceWith({
    ...defaultLibraryQuery,
    ...order,
  });
});

test("条件条单项移除保留搜索，删除全部同时清空筛选和搜索并保留排序", async () => {
  const keep = { text: "合成搜索", sort: "title", descending: false };
  localStorage.setItem(
    samplePrefix + "libraryQuery",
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
    "包含 作者：示例作者",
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
  const bar = screen.getByRole("group", { name: "当前条件" });
  const clear = within(bar).getByRole("button", { name: "删除全部" });
  expect(clear.title).toBe("删除全部（仅清空当前搜索和筛选，保留排序）");
  expect(clear.textContent).toBe("");
  expect(clear.previousElementSibling?.getAttribute("aria-label")).toBe(
    "搜索和筛选条件",
  );
  expect(clear.nextElementSibling?.querySelector("button")).toBe(
    button("保存为合集"),
  );
  const before = sent("library_query").length;
  fireEvent.click(clear);
  await waitFor(() =>
    expect(sent("library_query").slice(before)).toEqual([
      { ...defaultLibraryQuery, sort: keep.sort, descending: keep.descending },
    ]),
  );
  expect(screen.queryByRole("group", { name: "正在筛选" })).toBeNull();
  expect(screen.queryByRole("group", { name: "已生效条件" })).toBeNull();
  expect(within(bar).queryByRole("button", { name: "删除全部" })).toBeNull();
  expect(search()).toHaveProperty("value", "");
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

async function savedCollection(name: string) {
  saveCollection(name);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
}
function confirmUpdate() {
  const modal = within(screen.getByRole("dialog", { name: "更新合集" }));
  const confirm = modal.getByRole("button", { name: "确认更新" });
  expect(confirm).toHaveProperty("disabled", false);
  fireEvent.click(confirm);
}
function openCollections() {
  const link = button("合集");
  expect(link.hasAttribute("aria-expanded")).toBe(false);
  expect(link.querySelector(".sidebar-count")).toBeNull();
  fireEvent.click(link);
  expect(link.getAttribute("aria-current")).toBe("page");
}

test("合集保存、重名提示、总览计数、替换筛选与侧键历史、当前更新", async () => {
  localStorage.setItem(
    samplePrefix + "libraryQuery",
    JSON.stringify({ formats: ["zip"] }),
  );
  const { sent } = setup();
  const bar = within(await screen.findByRole("group", { name: "当前条件" }));
  for (const name of ["保存为合集", "更新指定合集"]) {
    const action = bar.getByRole("button", { name });
    expect(action.title).toBe(name);
    expect(action.textContent).toBe("");
  }
  await savedCollection("压缩包");
  expect(screen.queryByTitle("压缩包")).toBeNull();
  saveCollection("压缩包");
  await screen.findByText("合集名称已存在");
  fireEvent.click(within(screen.getByRole("dialog")).getByText("取消"));
  fireEvent.click(button("删除全部"));
  expect(bar.queryByRole("button", { name: "保存为合集" })).toBeNull();
  const update = await bar.findByRole("button", { name: "更新合集" });
  expect(update.title).toBe("更新合集「压缩包」");
  expect(update.textContent).toBe("");
  openCollections();
  const row = await screen.findByTitle("压缩包");
  expect(row.querySelector(".tile-label")?.textContent).toBe("压缩包3 部作品");
  const nav = within(screen.getByRole("navigation", { name: "主导航" }));
  expect(nav.queryByText("压缩包")).toBeNull();
  fireEvent.click(row);
  const formats = () => sent<LibraryQuery>("library_query").at(-1)?.formats;
  await waitFor(() => expect(formats()).toEqual(["zip"]));
  fireEvent.mouseDown(window, { button: 3 });
  await screen.findByTitle("压缩包");
  fireEvent.mouseDown(window, { button: 3 });
  await waitFor(() => expect(formats()).toEqual([]));
  fireEvent.mouseDown(window, { button: 4 });
  await screen.findByTitle("压缩包");
  fireEvent.mouseDown(window, { button: 4 });
  await waitFor(() => expect(formats()).toEqual(["zip"]));
  expect(button("资料库").getAttribute("aria-current")).toBe("page");
  fireEvent.click(button("收起侧栏"));
  fireEvent.click(button("删除全部"));
  fireEvent.click(button("更新合集"));
  expect(screen.getByRole("combobox", { name: "要更新的合集" })).toHaveProperty(
    "value",
    "1",
  );
  expect(screen.getByText(/将覆盖「压缩包」/)).toBeTruthy();
  expect(sent("collections_update")).toHaveLength(0);
  confirmUpdate();
  await screen.findByText("合集已更新");
  expect(screen.queryByTitle("压缩包")).toBeNull();
  expect(button("收藏")).toBeTruthy();
  openCollections();
  await waitFor(() =>
    expect(
      screen.getByTitle("压缩包").querySelector(".tile-label")?.textContent,
    ).toBe("压缩包8 部作品"),
  );
  fireEvent.click(button("展开侧栏"));
  expect(nav.queryByText("压缩包")).toBeNull();
  expect(nav.queryByRole("button", { name: /展开合集|收起合集/ })).toBeNull();
});

test("总览右键与操作按钮可改名、上下移动、指定更新、确认删除", async () => {
  localStorage.setItem(
    samplePrefix + "libraryQuery",
    JSON.stringify({ unrated: true }),
  );
  const { sent } = setup();
  await screen.findByRole("button", { name: "保存为合集" });
  await savedCollection("甲集");
  await savedCollection("乙集");
  fireEvent.click(button("删除全部"));
  openCollections();
  await screen.findByTitle("乙集");
  fireEvent.click(button("管理合集「乙集」"));
  expect(
    screen
      .getByRole("menuitem", { name: "下移" })
      .getAttribute("aria-disabled"),
  ).toBe("true");
  fireEvent.click(screen.getByRole("menuitem", { name: "下移" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "重命名" }));
  fillName("丙集");
  await screen.findByTitle("丙集");
  const order = () =>
    Array.from(
      document.querySelectorAll(".collections-page .series-book"),
      (row) => row.getAttribute("title"),
    );
  collectionMenu("丙集", "上移");
  await waitFor(() => expect(order()).toEqual(["丙集", "甲集"]));
  fireEvent.contextMenu(screen.getByTitle("丙集"));
  expect(
    screen
      .getByRole("menuitem", { name: "上移" })
      .getAttribute("aria-disabled"),
  ).toBe("true");
  fireEvent.click(screen.getByRole("menuitem", { name: "上移" }));
  fireEvent.click(screen.getByRole("menuitem", { name: "下移" }));
  await waitFor(() => expect(order()).toEqual(["甲集", "丙集"]));
  expect(sent("collections_move")).toEqual([
    { id: 2, position: 0 },
    { id: 2, position: 1 },
  ]);
  collectionMenu("甲集", "用当前筛选更新");
  expect(screen.getByText(/将覆盖「甲集」/)).toBeTruthy();
  expect(screen.getByText("筛选").parentElement?.textContent).toMatch(
    /筛选\s*不限/,
  );
  fireEvent.click(button("取消"));
  expect(sent("collections_update")).toEqual([{ id: 2, name: "丙集" }]);
  collectionMenu("甲集", "用当前筛选更新");
  confirmUpdate();
  await waitFor(() =>
    expect(sent("collections_update").at(-1)).toMatchObject({
      id: 1,
      query: { unrated: false },
    }),
  );
  await screen.findByText("合集已更新");
  collectionMenu("丙集", "删除合集");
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
  openCollections();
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
    samplePrefix + "libraryQuery",
    JSON.stringify({ unrated: true }),
  );
  setup({
    invoke: (name) => (name === "collections_update" ? pending : undefined),
  });
  await screen.findByRole("button", { name: "保存为合集" });
  await savedCollection("甲集");
  await savedCollection("乙集");
  openCollections();
  await screen.findByTitle("乙集");
  collectionMenu("乙集", "用当前筛选更新");
  confirmUpdate();
  expect(screen.getByTitle("甲集")).toHaveProperty("disabled", true);
  fireEvent.click(screen.getByTitle("甲集"));
  fireEvent.mouseDown(window, { button: 3 });
  expect(screen.getByRole("dialog", { name: "更新合集" })).toBeTruthy();
  await act(async () => finish());
  await screen.findByText("合集已更新");
  fireEvent.click(screen.getByTitle("甲集"));
  fireEvent.click(button("删除全部"));
  expect(
    (await screen.findByRole("button", { name: "更新合集" })).title,
  ).toContain("甲集");
});

test("仅进入总览才计算数量，不依赖旧展开偏好，资料库变化后刷新", async () => {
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
  openCollections();
  expect(
    (await screen.findByTitle("新作集")).querySelector(".tile-label")
      ?.textContent,
  ).toBe("新作集1 部作品");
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
    expect(
      screen.getByTitle("新作集").querySelector(".tile-label")?.textContent,
    ).toBe("新作集5 部作品"),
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
  expect(cover.src).toMatch(
    new RegExp("/cover/1\\?v=abc" + sampleQuery + "$", "u"),
  );
  fireEvent.error(cover);
  expect(within(seriesCard).getByLabelText("封面暂不可用")).toBeTruthy();
  await act(() =>
    emitMockEvent(EVENTS.thumbReady, {
      items: [{ editionId: 1, rev: "def" }],
    }),
  );
  expect(seriesCard.querySelector("img")?.src).toMatch(
    new RegExp("/cover/1\\?v=def" + sampleQuery + "$", "u"),
  );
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
    localStorage.setItem(samplePrefix + "filterBarOpen", initialPref);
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
    expect(localStorage.getItem(samplePrefix + "filterBarOpen")).toBe(
      initialPref,
    );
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
    expect(localStorage.getItem(samplePrefix + "filterBarOpen")).toBe(
      initialPref,
    );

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
    expect(localStorage.getItem(samplePrefix + "filterBarOpen")).toBe(
      initialPref,
    );

    // 手动点击「筛选」可正常展开筛选栏
    fireEvent.click(filterButton());
    expect(filterButton().getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("region", { name: "筛选条件" })).toBeTruthy();
    if (initialPref === "false") {
      fireEvent.click(filterButton());
      expect(localStorage.getItem(samplePrefix + "filterBarOpen")).toBe(
        "false",
      );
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
    expect(localStorage.getItem(samplePrefix + "filterBarOpen")).toBe(
      initialPref,
    );

    fireEvent.click(button("主页"));
    fireEvent.click(button("资料库"));
    expect(filterButton().getAttribute("aria-expanded")).toBe(initialPref);
    expect(localStorage.getItem(samplePrefix + "filterBarOpen")).toBe(
      initialPref,
    );
  },
);

test("点普通标签、系列与统计页标签仍保持默认展开筛选栏", async () => {
  localStorage.setItem(samplePrefix + "filterBarOpen", "false");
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
  expect(localStorage.getItem(samplePrefix + "filterBarOpen")).toBe("true");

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
  expect(localStorage.getItem(samplePrefix + "filterBarOpen")).toBe("true");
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
    samplePrefix + "libraryQuery",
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
      JSON.parse(localStorage.getItem(samplePrefix + "libraryTagLabels")!),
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
      JSON.parse(localStorage.getItem(samplePrefix + "libraryQuery")!),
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
    JSON.parse(localStorage.getItem(samplePrefix + "libraryTagLabels")!),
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
      samplePrefix + "libraryQuery",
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
      JSON.parse(localStorage.getItem(samplePrefix + "libraryTagLabels")!),
    ).toEqual([merged]);
  },
);
async function saveShelf() {
  await act(async () => {
    await withDeparture(async () => {});
  });
}

test.each([true, false])(
  "回切保留合集指定的模糊关键词搜索（本库默认 %s），改词回归偏好且只更新原合集",
  async (preference) => {
    const query = {
      ...defaultLibraryQuery,
      text: "示例",
      rootId: 1,
      seriesId: 1,
      includeTags: [1],
      expandAliases: !preference,
    };
    const item = {
      id: 31,
      name: "合成检索",
      query,
      tags: [author],
      seriesName: "示例系列",
      missingTags: [],
      count: 1,
    };
    writeUiPref("search.expandIp", preference ? "true" : "false");
    const { sent, invoke } = setup({
      invoke: (name) =>
        name === "collections_list"
          ? [item]
          : name === "collections_update"
            ? {}
            : undefined,
    });
    openCollections();
    fireEvent.click(await screen.findByTitle(item.name));
    const last = () => sent<LibraryQuery>("library_query").at(-1);
    await waitFor(() => expect(last()).toEqual(query));
    await saveShelf();
    expect(readScene()).toMatchObject({
      collectionId: 31,
      aliasOverride: !preference,
    });
    const saved = JSON.parse(
      localStorage.getItem(samplePrefix + "libraryQuery") ?? "{}",
    ) as object;
    expect(
      Object.keys(saved).some((k) =>
        ["aliasOverride", "collectionId", "expandAliases"].includes(k),
      ),
    ).toBe(false);
    cleanup();
    invoke.mockClear();
    render(<App />);
    await waitFor(() => expect(last()).toEqual(query));
    expect(button("资料库").getAttribute("aria-current")).toBe("page");
    expect(screen.queryByTitle(item.name)).toBeNull();
    expect(
      invoke.mock.calls.filter(([name]) => name === "collections_list"),
    ).toHaveLength(1);
    const calls = sent<LibraryQuery>("library_query").length;
    act(() => writeUiPref("search.expandIp", preference ? "true" : "false"));
    expect(sent<LibraryQuery>("library_query")).toHaveLength(calls);
    fireEvent.change(search(), { target: { value: "切回后修改" } });
    await waitFor(() =>
      expect(last()).toMatchObject({
        text: "切回后修改",
        expandAliases: preference,
      }),
    );
    fireEvent.click(button("更新合集"));
    expect(screen.getByText(/将覆盖「合成检索」/)).toBeTruthy();
    confirmUpdate();
    await waitFor(() =>
      expect(sent("collections_update")).toEqual([
        {
          id: 31,
          query: { ...query, text: "切回后修改", expandAliases: preference },
        },
      ]),
    );
  },
);

test("只搜原词在同次搜索回切时保留，未防抖的新输入与重置不沿用", async () => {
  const { invoke, sent } = setup({
    invoke: (name) =>
      name === "search_assist"
        ? { suggestions: [], related: ["同义词"] }
        : undefined,
  });
  fireEvent.change(search(), { target: { value: "原词" } });
  fireEvent.click(await screen.findByText("只搜原词"));
  const last = () => sent<LibraryQuery>("library_query").at(-1);
  await waitFor(() =>
    expect(last()).toMatchObject({ text: "原词", expandAliases: false }),
  );
  await saveShelf();
  cleanup();
  invoke.mockClear();
  render(<App />);
  await waitFor(() =>
    expect(last()).toMatchObject({ text: "原词", expandAliases: false }),
  );
  fireEvent.change(search(), { target: { value: "新词" } });
  await saveShelf();
  expect(readScene().aliasOverride).toBeUndefined();
  cleanup();
  invoke.mockClear();
  render(<App />);
  await waitFor(() =>
    expect(last()).toMatchObject({ text: "新词", expandAliases: true }),
  );
  fireEvent.focus(search());
  fireEvent.click(await screen.findByText("只搜原词"));
  await saveShelf();
  expect(readScene().aliasOverride).toBe(false);
  cleanup();
  resetUiPrefs();
  expect(readScene().aliasOverride).toBeUndefined();
});

test("已删除的合集解除关联，异步校验失效引用后保留本次模糊关键词选择", async () => {
  let available = true;
  const query = {
    ...defaultLibraryQuery,
    text: "合成",
    rootId: 999,
    seriesId: 999,
    includeTags: [999],
    expandAliases: false,
  };
  const item = {
    id: 37,
    name: "即将移除",
    query,
    tags: [],
    seriesName: null,
    missingTags: [],
    count: 0,
  };
  const { invoke, sent } = setup({
    invoke: (name) =>
      name === "collections_list" ? (available ? [item] : []) : undefined,
  });
  openCollections();
  fireEvent.click(await screen.findByTitle(item.name));
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)).toEqual(query),
  );
  await saveShelf();
  expect(readScene().collectionId).toBe(37);
  cleanup();
  available = false;
  invoke.mockClear();
  render(<App />);
  await waitFor(() =>
    expect(sent<LibraryQuery>("library_query").at(-1)).toMatchObject({
      text: "合成",
      expandAliases: false,
      rootId: null,
      seriesId: null,
      includeTags: [],
    }),
  );
  await saveShelf();
  expect(readScene().collectionId).toBeUndefined();
  expect(screen.queryByRole("button", { name: "更新合集" })).toBeNull();
});

test("合集核验未完成时回切保留旧现场，迟到的目录不覆盖新选择，过期代次不复用同号合集", async () => {
  const mount = () =>
    renderHook(() => {
      const filters = useLibraryFilters();
      useLibraryScene("library", { current: null }, undefined, filters);
      return filters;
    });
  const first = mount();
  const saved = {
    query: { ...defaultLibraryQuery, text: "合成原词", expandAliases: false },
    aliasOverride: false,
    collectionId: 11,
    tags: [],
    ready: true,
  };
  act(() => first.result.current.restoreSnapshot(saved));
  await saveShelf();
  first.unmount();

  let done!: () => void;
  const pending = new Promise<void>((resolve) => {
    done = resolve;
  });
  const list = vi.fn(async () => {
    await pending;
    return [{ id: 11 }];
  });
  mockIPC(list);
  const back = mount();
  expect(back.result.current.ready).toBe(false);
  await saveShelf();
  expect(readScene()).toMatchObject({ collectionId: 11, aliasOverride: false });
  act(() =>
    back.result.current.restoreSnapshot({
      ...saved,
      collectionId: 15,
      aliasOverride: true,
    }),
  );
  await act(async () => {
    done();
    await pending;
  });
  expect(back.result.current.snapshot.collectionId).toBe(15);
  expect(back.result.current.query.expandAliases).toBe(true);
  back.unmount();

  const key = samplePrefix + "scene." + sampleLibrary.dataGeneration;
  const stale = localStorage.getItem(key)!;
  localStorage.removeItem(key);
  localStorage.setItem(samplePrefix + "scene.0", stale);
  localStorage.setItem(
    key.replace(sampleLibrary.libraryUid, "b".repeat(32)),
    stale,
  );
  const fresh = mount();
  expect(fresh.result.current.snapshot.collectionId).toBeUndefined();
  expect(fresh.result.current.query.expandAliases).toBe(true);
  expect(list).toHaveBeenCalledOnce();
});

test("合集已指定本库默认扩展时点击选中项或键盘收起不提交，不改变草稿", () => {
  const setOverride = vi.fn();
  const onChange = vi.fn();
  const value = 'title:"合成" -tag:原词';
  render(
    <LibrarySearch
      value={value}
      onChange={onChange}
      defaultExpand
      override
      setOverride={setOverride}
    />,
  );
  fireEvent.focus(search());
  const current = button("默认搜索");
  expect(current.getAttribute("aria-pressed")).toBe("true");
  expect(current.querySelector("svg")).toBeTruthy();
  expect(button("只搜原词").querySelector("svg")).toBeTruthy();
  fireEvent.click(current);
  fireEvent.keyDown(current, { key: "Escape" });
  expect(screen.queryByRole("group", { name: "本次搜索" })).toBeNull();
  expect(search()).toHaveProperty("value", value);
  expect(setOverride).not.toHaveBeenCalled();
  expect(onChange).not.toHaveBeenCalled();
});

test("原词标记和建议共用搜索框外的定位层，接缝只有一条线且四角跟随主题", async () => {
  const { styles } = await vi.importActual<{ styles: string }>(
    "../../styles/loadCss.mjs",
  );
  render(
    <div className="library-page">
      <style>{styles}</style>
      <LibrarySearch
        value="示例"
        onChange={vi.fn()}
        defaultExpand
        override={false}
        setOverride={vi.fn()}
      />
    </div>,
  );
  fireEvent.focus(search());
  const box = search().closest(".search-box")!;
  const panel = button("只搜原词").closest(".tag-suggestions")!;
  expect(box.contains(screen.getByText("原词"))).toBe(true);
  expect(getComputedStyle(box.parentElement!).position).toBe("relative");
  expect(getComputedStyle(box).position).not.toBe("relative");
  expect(getComputedStyle(panel.parentElement!).position).toBe("static");
  expect(getComputedStyle(panel).position).toBe("absolute");
  expect(getComputedStyle(panel).insetInline).toBe("0");
  expect(getComputedStyle(panel).borderTopWidth).toBe("0px");
  const root = document.documentElement;
  const corners = () => [
    getComputedStyle(box).borderTopLeftRadius,
    getComputedStyle(box).borderTopRightRadius,
    getComputedStyle(panel).borderBottomLeftRadius,
    getComputedStyle(panel).borderBottomRightRadius,
  ];
  try {
    expect(corners()).toEqual(Array(4).fill("4px"));
    root.dataset.sharpCorners = "true";
    expect(corners()).toEqual(Array(4).fill("0px"));
  } finally {
    delete root.dataset.sharpCorners;
  }
});

test("补全失败保留输入和模式，收起后不重试，改词后能再次选择建议", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  let failed = false;
  const { sent } = setup({
    invoke(name) {
      if (name === "search_assist" && !failed) {
        failed = true;
        throw {
          code: "library_offline",
          message: "示例补全连接中断",
          retryable: true,
          detail: null,
        } satisfies IpcError;
      }
    },
  });
  await advance(0);
  fireEvent.change(search(), { target: { value: "暂时失败" } });
  await advance(250);
  expect(screen.getByText("示例补全连接中断")).toBeTruthy();
  expect(button("默认搜索").getAttribute("aria-pressed")).toBe("true");
  expect(search()).toHaveProperty("value", "暂时失败");
  const count = sent("library_query").length;
  fireEvent.keyDown(search(), { key: "Escape" });
  await advance(250);
  expect(search().getAttribute("aria-expanded")).toBe("false");
  expect(sent("search_assist")).toHaveLength(1);
  expect(sent("library_query")).toHaveLength(count);
  fireEvent.change(search(), { target: { value: "author:示" } });
  await advance(200);
  fireEvent.keyDown(search(), { key: "ArrowUp" });
  fireEvent.keyDown(search(), { key: "Enter" });
  expect(search()).toHaveProperty("value", "author:示例作者");
  expect(search().getAttribute("aria-expanded")).toBe("false");
});

test("下拉开合不触发额外查询，只搜原词无结果时仍可恢复本库默认", async () => {
  const { sent } = setup();
  const text = 'title:"未命中合成词" -tag:示例';
  const queries = () => sent<LibraryQuery>("library_query");
  fireEvent.change(search(), { target: { value: text } });
  await waitFor(() =>
    expect(queries().at(-1)).toMatchObject({ text, expandAliases: true }),
  );
  const count = queries().length;
  const assists = sent("search_assist").length;
  fireEvent.keyDown(search(), { key: "Escape" });
  expect(screen.queryByRole("button", { name: "只搜原词" })).toBeNull();
  fireEvent.click(search());
  expect(button("默认搜索").getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(button("默认搜索"));
  fireEvent.click(button("搜索语法"));
  fireEvent.blur(search());
  fireEvent.focus(search());
  await act(() => new Promise<void>((resolve) => setTimeout(resolve, 250)));
  expect(queries()).toHaveLength(count);
  expect(sent("search_assist")).toHaveLength(assists);
  fireEvent.click(button("只搜原词"));
  await waitFor(() =>
    expect(queries().at(-1)).toMatchObject({ text, expandAliases: false }),
  );
  expect(button("只搜原词").getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(button("只搜原词"));
  fireEvent.keyDown(search(), { key: "Escape" });
  await act(() => new Promise<void>((resolve) => setTimeout(resolve, 250)));
  expect(queries()).toHaveLength(count + 1);
  expect(sent("search_assist")).toHaveLength(assists);
  expect(screen.getByText("原词")).toBeTruthy();
  fireEvent.click(search());
  fireEvent.click(button("默认搜索"));
  await waitFor(() =>
    expect(queries().at(-1)).toMatchObject({ text, expandAliases: true }),
  );
  expect(queries()).toHaveLength(count + 2);
  await saveShelf();
  expect(readScene().aliasOverride).toBeUndefined();
  expect(localStorage.getItem(samplePrefix + "search.expandIp")).toBeNull();
});

test("摘要点标签保留原词模式和其他条件，收起筛选栏可在外栏独立切换与删除", async () => {
  localStorage.setItem(
    samplePrefix + "libraryQuery",
    JSON.stringify({ formats: ["zip"], excludeTags: [3] }),
  );
  const { sent } = setup();
  const text = 'title:"00001" -tag:未命中';
  const input = await screen.findByRole("combobox", { name: "搜索作品" });
  fireEvent.change(input, { target: { value: text } });
  fireEvent.click(button("只搜原词"));
  fireEvent.keyDown(input, { key: "Escape" });
  const keep = { text, formats: ["zip"], expandAliases: false };
  const check = (includeTags: number[], excludeTags: number[]) =>
    waitFor(() =>
      expect(sent<LibraryQuery>("library_query").at(-1)).toMatchObject({
        ...keep,
        includeTags,
        excludeTags,
      }),
    );
  await check([], [3]);
  fireEvent.click(await screen.findByText(sample(1)));
  fireEvent.click(
    await screen.findByRole("button", { name: "筛选 Tag 示例作者" }),
  );
  await check([1], [3]);
  expect(search()).toHaveProperty("value", text);
  fireEvent.click(button(/^筛选/));
  fireEvent.click(button(/^筛选/));
  expect(screen.queryByLabelText("筛选条件")).toBeNull();
  const outside = within(screen.getByRole("group", { name: "正在筛选" }));
  fireEvent.click(outside.getByLabelText("作者：示例作者，改为排除"));
  await check([], [3, 1]);
  fireEvent.click(outside.getByLabelText("作者：示例作者，改为包含"));
  await check([1], [3]);
  fireEvent.click(outside.getByLabelText("移除条件 排除 个人：待读"));
  await check([1], []);
  fireEvent.click(outside.getByLabelText("移除条件 包含 作者：示例作者"));
  await check([], []);
  expect(screen.queryByLabelText("筛选条件")).toBeNull();
});

test("切库按库恢复同词模式与清空，外部点标签直接提交防抖草稿", async () => {
  const mount = () =>
    renderHook(() => {
      const filters = useLibraryFilters();
      useLibraryScene("library", { current: null }, undefined, filters);
      return filters;
    });
  const bound = vi.spyOn(desktop, "boundLibrary");
  const a = mount();
  act(() => a.result.current.update({ text: "同词", expandAliases: false }));
  await saveShelf();
  a.unmount();
  bound.mockReturnValue({ ...sampleLibrary, libraryUid: "b".repeat(32) });
  const b = mount();
  expect(b.result.current.search).toBe("");
  act(() => b.result.current.update({ text: "同词" }));
  expect(b.result.current.query.expandAliases).toBe(true);
  act(() => b.result.current.update(defaultLibraryQuery));
  await saveShelf();
  b.unmount();
  bound.mockRestore();
  const back = mount();
  expect(back.result.current.query).toMatchObject({
    text: "同词",
    expandAliases: false,
  });
  act(() => back.result.current.setSearch("新草稿"));
  act(() => back.result.current.showOnly(author));
  expect(back.result.current.query).toMatchObject({
    text: "新草稿",
    expandAliases: true,
    includeTags: [1],
  });
  act(() => back.result.current.showOnly(author));
  expect(back.result.current.query.includeTags).toEqual([1]);
});

test.each([
  { before: "", typed: "00001", expanded: true },
  { before: "00001", typed: "0000", expanded: true },
  { before: "00001", typed: "", expanded: true },
  { before: "00001", typed: "00001", expanded: false },
])(
  "输入「$before」→「$typed」后 65 毫秒点摘要作者，后退仅撤销作者，前进恢复作者",
  async ({ before, typed, expanded }) => {
    const { sent } = setup();
    if (before) {
      fireEvent.change(search(), { target: { value: before } });
      fireEvent.click(button("只搜原词"));
      fireEvent.keyDown(search(), { key: "Escape" });
      await waitFor(() =>
        expect(sent<LibraryQuery>("library_query").at(-1)).toMatchObject({
          text: before,
          expandAliases: false,
        }),
      );
    }
    const work = await screen.findByText(sample(1));
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const queries = () => sent<LibraryQuery>("library_query");
    const start = queries().length;
    if (before === typed)
      fireEvent.change(search(), { target: { value: "临时输入" } });
    fireEvent.change(search(), { target: { value: typed } });
    fireEvent.blur(search());
    fireEvent.click(work);
    await advance(65);
    fireEvent.click(button("筛选 Tag 示例作者"));
    await advance(0);
    expect(search()).toHaveProperty("value", typed);
    fireEvent.mouseDown(window, { button: 3 });
    await advance(0);
    expect(search()).toHaveProperty("value", typed);
    fireEvent.mouseDown(window, { button: 4 });
    await advance(250);
    expect(search()).toHaveProperty("value", typed);
    expect(
      queries()
        .slice(start)
        .map(({ text, expandAliases, includeTags }) => [
          text,
          expandAliases,
          includeTags,
        ]),
    ).toEqual([
      [typed || null, expanded, [1]],
      [typed || null, expanded, []],
      [typed || null, expanded, [1]],
    ]);
  },
);

test.each([
  { typed: "00002", action: "移除条件 搜索：00001", change: { text: null } },
  { typed: "", action: "移除条件 搜索：00001", change: { text: null } },
  { typed: "00002", action: "移除条件 格式：ZIP", change: { formats: [] } },
  { typed: "", action: "移除条件 格式：ZIP", change: { formats: [] } },
  {
    typed: "00002",
    action: "作者：示例作者，改为排除",
    change: { includeTags: [], excludeTags: [1] },
  },
  { typed: "", action: "改为降序", change: { descending: true } },
  {
    typed: "00001",
    action: "删除全部",
    change: { text: null, formats: [], includeTags: [], expandAliases: true },
  },
  {
    typed: "00002",
    action: "删除全部",
    change: { text: null, formats: [], includeTags: [] },
  },
  {
    typed: "00002",
    action: "重置搜索和筛选",
    change: { text: null, formats: [], includeTags: [] },
  },
])(
  "防抖中输入「$typed」点击「$action」，只发最终请求，侧键只撤销或重做一步",
  async ({ typed, action, change }) => {
    const initial = {
      ...defaultLibraryQuery,
      text: "00001",
      includeTags: [1],
      formats: ["zip"],
      sort: "title",
      descending: false,
    };
    localStorage.setItem(
      samplePrefix + "libraryQuery",
      JSON.stringify(initial),
    );
    const { sent } = setup();
    const queries = () => sent<LibraryQuery>("library_query");
    fireEvent.focus(await screen.findByRole("combobox", { name: "搜索作品" }));
    fireEvent.click(button("只搜原词"));
    fireEvent.keyDown(search(), { key: "Escape" });
    fireEvent.click(button(/^筛选/));
    await waitFor(() =>
      expect(queries().at(-1)).toEqual({ ...initial, expandAliases: false }),
    );

    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const start = queries().length;
    fireEvent.change(search(), { target: { value: typed } });
    fireEvent.blur(search());
    await advance(65);
    if (action === "重置搜索和筛选") {
      fireEvent.click(button("更多"));
      fireEvent.click(screen.getByRole("menuitem", { name: action }));
    } else {
      fireEvent.click(button(action));
    }
    const before = {
      ...initial,
      text: typed || null,
      expandAliases: typed !== initial.text,
    };
    const after = { ...before, ...change };
    await advance(0);
    expect(queries().slice(start)).toEqual([after]);
    await advance(250);
    for (const side of [3, 3, 4, 4]) {
      fireEvent.mouseDown(window, { button: side });
      await advance(250);
    }
    expect(queries().slice(start)).toEqual([
      after,
      before,
      initial,
      before,
      after,
    ]);
  },
);

test("本库默认不扩展时仍能单独撤销原词模式，恢复默认不改偏好", async () => {
  writeUiPref("search.expandIp", "false");
  const { sent } = setup();
  fireEvent.change(search(), { target: { value: "00001" } });
  await waitFor(() =>
    expect(sent("library_query").at(-1)).toMatchObject({
      text: "00001",
      expandAliases: false,
    }),
  );
  fireEvent.click(button("只搜原词"));
  fireEvent.keyDown(search(), { key: "Escape" });
  fireEvent.mouseDown(window, { button: 3 });
  expect(search()).toHaveProperty("value", "00001");
  fireEvent.focus(search());
  expect(button("默认搜索").getAttribute("aria-pressed")).toBe("true");
  fireEvent.keyDown(search(), { key: "Escape" });
  fireEvent.mouseDown(window, { button: 4 });
  fireEvent.focus(search());
  expect(button("只搜原词").getAttribute("aria-pressed")).toBe("true");
  fireEvent.click(button("默认搜索"));
  await saveShelf();
  expect(readScene().aliasOverride).toBeUndefined();
  expect(localStorage.getItem(samplePrefix + "search.expandIp")).toBe("false");
  expect(sent("library_query").at(-1)).toMatchObject({
    text: "00001",
    expandAliases: false,
  });
});

test("普通防抖提交后退到上个词，前进只查询新词", async () => {
  const { sent } = setup();
  const queries = () => sent<LibraryQuery>("library_query");
  fireEvent.change(search(), { target: { value: "00001" } });
  fireEvent.click(button("只搜原词"));
  await waitFor(() =>
    expect(queries().at(-1)).toMatchObject({
      text: "00001",
      expandAliases: false,
    }),
  );
  fireEvent.change(search(), { target: { value: "00002" } });
  fireEvent.blur(search());
  await waitFor(() =>
    expect(queries().at(-1)).toMatchObject({
      text: "00002",
      expandAliases: true,
    }),
  );
  const start = queries().length;
  fireEvent.mouseDown(window, { button: 3 });
  expect(search()).toHaveProperty("value", "00001");
  await waitFor(() =>
    expect(queries().at(-1)).toMatchObject({
      text: "00001",
      expandAliases: false,
    }),
  );
  fireEvent.mouseDown(window, { button: 4 });
  expect(search()).toHaveProperty("value", "00002");
  await waitFor(() =>
    expect(queries().at(-1)).toMatchObject({
      text: "00002",
      expandAliases: true,
    }),
  );
  expect(
    queries()
      .slice(start)
      .map((query) => query.text),
  ).toEqual(["00001", "00002"]);
});

test("显式重置后侧键往返不恢复离开书架时的草稿或原词模式", async () => {
  const { sent } = setup();
  fireEvent.change(search(), { target: { value: "00001" } });
  fireEvent.click(button("只搜原词"));
  fireEvent.change(search(), { target: { value: "新草稿" } });
  fireEvent.blur(search());
  fireEvent.click(button("设置"));
  const reset = await screen.findByRole<HTMLButtonElement>("button", {
    name: "恢复界面偏好默认值",
  });
  await waitFor(() => expect(reset.disabled).toBe(false));
  fireEvent.click(reset);
  fireEvent.click(button("恢复默认值"));
  const queries = () => sent<LibraryQuery>("library_query");
  const start = queries().length;
  for (const side of [3, 4, 3]) {
    fireEvent.mouseDown(window, { button: side });
    if (side === 3) expect(search()).toHaveProperty("value", "");
  }
  await waitFor(() => expect(queries().length).toBeGreaterThan(start));
  for (const query of queries().slice(start))
    expect(query).toMatchObject({
      text: null,
      expandAliases: true,
      includeTags: [],
    });
});

test("历史草稿改词时脱离旧合集和临时覆盖，同词仍保留，重置后没有草稿", () => {
  const { result } = renderHook(useLibraryFilters);
  act(() =>
    result.current.restoreSnapshot({
      query: { ...defaultLibraryQuery, text: "合集词", includeTags: [1] },
      aliasOverride: false,
      collectionId: 42,
      tags: [author],
      ready: true,
    }),
  );
  act(() => result.current.setSearch("合集词"));
  expect(result.current.historySnapshot()).toBe(result.current.snapshot);
  act(() => result.current.setSearch("新词"));
  expect(result.current.historySnapshot()).toMatchObject({
    query: { text: "新词", includeTags: [1] },
    aliasOverride: undefined,
    collectionId: undefined,
  });
  expect(result.current.snapshot.collectionId).toBe(42);
  act(() => {
    result.current.reset();
  });
  expect(result.current.historySnapshot()).toBe(result.current.snapshot);
  expect(result.current.search).toBe("");
});

test.each([150, 260])(
  "顶部候选在 %i ms 直接转为精确包含，保留前词、原词模式和其他筛选",
  async (delay) => {
    localStorage.setItem(
      samplePrefix + "libraryQuery",
      JSON.stringify({
        text: 'title:"甲 乙" -source:示例',
        formats: ["zip"],
        excludeTags: [3],
      }),
    );
    const { sent } = setup();
    const input = await screen.findByRole("combobox", { name: "搜索作品" });
    const text = (input as HTMLInputElement).value;
    fireEvent.focus(input);
    fireEvent.click(button("只搜原词"));
    await waitFor(() =>
      expect(sent("library_query").at(-1)).toMatchObject({
        text,
        expandAliases: false,
      }),
    );
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const start = sent("library_query").length;
    fireEvent.change(input, { target: { value: text + " " } });
    fireEvent.change(input, { target: { value: text + " 作者：示" } });
    await advance(delay);
    fireEvent.click(button("包含 作者：示例作者"));
    await advance(250);
    const keep = {
      text,
      expandAliases: false,
      formats: ["zip"],
      excludeTags: [3],
    };
    expect(input).toHaveProperty("value", text);
    expect(sent("library_query").at(-1)).toMatchObject({
      ...keep,
      includeTags: [1],
    });
    expect(sent("library_query")).toHaveLength(start + (delay < 200 ? 1 : 2));
    expect(screen.getAllByRole("button", { name: "删除全部" })).toHaveLength(1);
    expect(
      screen.queryByRole("button", {
        name: /仅清筛选|全部清除|清除搜索和筛选/,
      }),
    ).toBeNull();
    fireEvent.mouseDown(window, { button: 3 });
    await advance(250);
    expect(sent("library_query").at(-1)).toMatchObject({
      ...keep,
      includeTags: [],
    });
    fireEvent.mouseDown(window, { button: 4 });
    await advance(250);
    expect(sent("library_query").at(-1)).toMatchObject({
      ...keep,
      includeTags: [1],
    });
    expect(search()).toHaveProperty("value", text);
  },
);

test("叠加 Tag 使用同一输入查完整名称，组合输入、取消、清空和侧键不提交临时词", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const text = "原搜索";
  const tag = { ...author, name: "甲 乙" };
  localStorage.setItem(
    samplePrefix + "libraryQuery",
    JSON.stringify({ text, status: "ok" }),
  );
  const { sent } = setup({
    invoke(name, payload) {
      if (
        name === "search_assist" &&
        (payload as { args: { text: string } }).args.text === 'author:"甲 乙"'
      )
        return {
          suggestions: [{ tag, matchedAlias: null, workCount: 3 }],
          related: [],
        };
    },
  });
  await advance(200);
  const input = search();
  fireEvent.focus(input);
  fireEvent.click(button("只搜原词"));
  await advance(250);
  const start = sent("library_query").length;
  const initialAssist = sent("search_assist").length;
  function choose() {
    fireEvent.click(input);
    fireEvent.click(button("叠加 Tag"));
    expect(search()).toBe(input);
    expect(input).toHaveProperty("value", "");
  }
  choose();
  fireEvent.compositionStart(input);
  fireEvent.change(input, { target: { value: "作者：甲 y" } });
  fireEvent.keyDown(input, { key: "Enter", isComposing: true });
  await advance(250);
  expect(sent("search_assist")).toHaveLength(initialAssist);
  fireEvent.compositionEnd(input, { target: { value: "作者：甲 乙" } });
  await advance(150);
  expect(button("排除 作者：甲 乙")).toBeTruthy();
  fireEvent.mouseDown(window, { button: 3 });
  expect(input).toHaveProperty("value", text);
  expect(input.getAttribute("aria-expanded")).toBe("false");
  await advance(250);
  expect(sent("search_assist")).toHaveLength(initialAssist + 1);
  choose();
  fireEvent.change(input, { target: { value: "临时输入" } });
  fireEvent.change(input, { target: { value: "" } });
  fireEvent.keyDown(input, { key: "Escape" });
  expect(input).toHaveProperty("value", text);
  choose();
  fireEvent.change(input, { target: { value: "放弃稿件" } });
  fireEvent.click(button("取消"));
  expect(input).toHaveProperty("value", text);
  fireEvent.blur(input);
  await advance(250);
  expect(sent("library_query")).toHaveLength(start);
  expect(sent("search_assist")).toHaveLength(initialAssist + 1);
  choose();
  fireEvent.change(input, { target: { value: "作者：甲 乙" } });
  await advance(250);
  fireEvent.click(button("排除 作者：甲 乙"));
  await advance(250);
  expect(sent("library_query")).toHaveLength(start + 1);
  expect(sent("library_query").at(-1)).toMatchObject({
    text,
    status: "ok",
    excludeTags: [1],
    includeTags: [],
    expandAliases: false,
  });
  expect(input).toHaveProperty("value", text);
  expect(input.getAttribute("aria-expanded")).toBe("false");
  expect(sent("work_add_tag")).toHaveLength(0);
});

test("普通输入组合期间不查半成品，叠加模式的回车仅在选中建议后包含", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const { sent } = setup();
  await advance(0);
  const input = search();
  const initial = sent("library_query").length;
  fireEvent.focus(input);
  fireEvent.compositionStart(input);
  fireEvent.change(input, { target: { value: "zhong" } });
  fireEvent.keyDown(input, { key: "Enter", isComposing: true });
  await advance(250);
  expect(sent("library_query")).toHaveLength(initial);
  expect(sent("search_assist")).toHaveLength(0);
  fireEvent.compositionEnd(input, { target: { value: "中文" } });
  await advance(250);
  expect(sent("library_query").at(-1)).toMatchObject({ text: "中文" });
  fireEvent.click(button("叠加 Tag"));
  fireEvent.change(input, { target: { value: "个人：待" } });
  await advance(155);
  fireEvent.keyDown(input, { key: "Enter" });
  expect(input).toHaveProperty("value", "中文");
  expect(sent("library_query")).toHaveLength(initial + 1);
  fireEvent.click(input);
  fireEvent.click(button("叠加 Tag"));
  fireEvent.change(input, { target: { value: "个人：待" } });
  await advance(160);
  fireEvent.keyDown(input, { key: "ArrowDown" });
  fireEvent.keyDown(input, { key: "Enter" });
  await advance(250);
  expect(sent("library_query").at(-1)).toMatchObject({
    text: "中文",
    includeTags: [3],
  });
  expect(screen.queryByRole("listbox", { name: "搜索作品建议" })).toBeNull();
});

test("列表与封面墙共用一行当前条件，展开筛选仍在作品上方，空态保留", async () => {
  setup();
  const strip = screen.getByRole("group", { name: "当前条件" });
  const scroll = within(strip).getByRole("group", { name: "搜索和筛选条件" });
  function expectEmpty() {
    expect(strip.textContent).toBe("");
    expect(scroll.childElementCount).toBe(0);
    expect(scroll.hasAttribute("tabindex")).toBe(false);
    expect(
      within(strip).queryByRole("button", { name: "删除全部" }),
    ).toBeNull();
  }
  expectEmpty();
  fireEvent.click(button("文字列表"));
  fireEvent.click(button("筛选"));
  const panel = screen.getByRole("region", { name: "筛选条件" });
  expect(panel.nextElementSibling).toBe(strip);
  const list = await screen.findByRole("grid", { name: "作品列表" });
  expect(
    strip.compareDocumentPosition(list) & Node.DOCUMENT_POSITION_FOLLOWING,
  ).toBeTruthy();
  fireEvent.click(within(panel).getByRole("checkbox", { name: /^ZIP/ }));
  expect(within(strip).getByText("格式：ZIP")).toBeTruthy();
  expect(scroll.tabIndex).toBe(0);
  fireEvent.click(button(/^筛选/));
  fireEvent.click(button("删除全部"));
  fireEvent.click(button("封面墙"));
  expect(screen.getByRole("group", { name: "当前条件" })).toBe(strip);
  expectEmpty();
});

test.each([true, false])(
  "已有文件夹开关 %s 优先于默认值，窄栏保留两个入口且不改设置组",
  async (folders) => {
    const groups = JSON.stringify({ folders, collections: false });
    const settings = JSON.stringify({ global: false });
    localStorage.setItem("benzi.ui.sidebar.groups", groups);
    localStorage.setItem("benzi.ui.settings.expanded", settings);
    setup();
    const nav = within(screen.getByRole("navigation", { name: "主导航" }));
    expect(button("文件夹").getAttribute("aria-expanded")).toBe(
      String(folders),
    );
    expect(Boolean(nav.queryByRole("button", { name: "根目录" }))).toBe(
      folders,
    );
    fireEvent.click(button("收起侧栏"));
    expect(button("根目录")).toBeTruthy();
    expect(button("文件夹含义")).toBeTruthy();
    openCollections();
    expect(await screen.findByText(/即可创建智能合集/)).toBeTruthy();
    fireEvent.click(button("展开侧栏"));
    expect(button("文件夹").getAttribute("aria-expanded")).toBe(
      String(folders),
    );
    expect(localStorage.getItem("benzi.ui.sidebar.groups")).toBe(groups);
    expect(localStorage.getItem("benzi.ui.settings.expanded")).toBe(settings);
  },
);

function savedRow(id: number, name: string) {
  return {
    id,
    name,
    count: id,
    query: { ...defaultLibraryQuery, formats: ["cbz"] },
    tags: [],
    missingTags: [],
    seriesName: null,
  };
}

test("旧展开偏好关闭、收窄侧栏时，普通筛选可指定非当前合集，加载失败可重试，取消不写", async () => {
  localStorage.setItem(
    "benzi.ui.sidebar.groups",
    JSON.stringify({ collections: false }),
  );
  localStorage.setItem("benzi.ui.sidebar.collapsed", "true");
  localStorage.setItem(
    samplePrefix + "libraryQuery",
    JSON.stringify({ status: "ok", ratingMin: 7 }),
  );
  let fail = true;
  const rows = [savedRow(5, "甲"), savedRow(9, "乙")];
  const { sent } = setup({
    invoke(name) {
      if (name === "collections_list" && fail) {
        fail = false;
        throw {
          code: "library_offline",
          message: "合成目录暂不可读",
          detail: null,
          retryable: true,
        };
      }
      if (name === "collections_list") return rows;
      if (name === "collections_update") return {};
    },
  });
  const choose = () => screen.getByRole("combobox", { name: "要更新的合集" });
  const confirm = () => button("确认更新");
  const update = await screen.findByRole("button", { name: "更新指定合集" });
  fireEvent.click(update);
  expect(confirm()).toHaveProperty("disabled", true);
  fireEvent.click(await screen.findByRole("button", { name: "重新加载合集" }));
  await waitFor(() => expect(choose()).toHaveProperty("value", ""));
  expect(confirm()).toHaveProperty("disabled", true);
  fireEvent.change(choose(), { target: { value: "9" } });
  expect(screen.getByText(/将覆盖「乙」/)).toBeTruthy();
  fireEvent.mouseDown(window, { button: 3 });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(sent("collections_update")).toHaveLength(0);
  fireEvent.click(update);
  expect(choose()).toHaveProperty("value", "");
  fireEvent.change(choose(), { target: { value: "9" } });
  fireEvent.keyDown(choose(), { key: "Enter" });
  expect(sent("collections_update")).toHaveLength(0);
  const submit = confirm();
  fireEvent.click(submit);
  fireEvent.click(submit);
  await screen.findByText("合集已更新");
  expect(sent("collections_update")).toEqual([
    { id: 9, query: { ...defaultLibraryQuery, status: "ok", ratingMin: 7 } },
  ]);
});

test("打开总览前的输入还没防抖，按确认显示的条件保存；失败保留目标，重试前复核", async () => {
  let fail = true;
  const { sent } = setup({
    invoke(name) {
      if (name === "collections_list") return [savedRow(3, "已有合集")];
      if (name === "collections_update") {
        if (!fail) return {};
        fail = false;
        throw {
          code: "busy",
          message: "合成写入忙",
          detail: null,
          retryable: true,
        };
      }
    },
  });
  fireEvent.change(search(), { target: { value: "尚未防抖" } });
  openCollections();
  await screen.findByTitle("已有合集");
  collectionMenu("已有合集", "用当前筛选更新");
  expect(screen.getByText(/尚未防抖/)).toBeTruthy();
  confirmUpdate();
  await screen.findByText("合成写入忙");
  expect(screen.getByRole("combobox", { name: "要更新的合集" })).toHaveProperty(
    "value",
    "3",
  );
  confirmUpdate();
  await screen.findByText("合集已更新");
  expect(sent("collections_update")).toEqual(
    Array(2).fill({
      id: 3,
      query: { ...defaultLibraryQuery, text: "尚未防抖" },
    }),
  );
  fireEvent.click(button("资料库"));
  expect(search()).toHaveProperty("value", "尚未防抖");
});

test.each(["用当前筛选更新", "删除合集", "重命名", "下移"])(
  "提交「%s」时若合集名称、原条件或位置变化，拒绝使用旧对象",
  async (action) => {
    let rows = [savedRow(7, "先前名称"), savedRow(9, "保留")];
    const { sent } = setup({
      invoke(name) {
        if (name === "collections_list") return rows;
      },
    });
    openCollections();
    await screen.findByTitle("先前名称");
    rows =
      action === "下移"
        ? [...rows].reverse()
        : action === "用当前筛选更新"
          ? [
              { ...rows[0], query: { ...rows[0].query, text: "另一次修改" } },
              rows[1],
            ]
          : [savedRow(7, "后来名称"), rows[1]];
    collectionMenu("先前名称", action);
    if (action === "删除合集") fireEvent.click(button("删除"));
    if (action === "重命名") fillName("自己的新名");
    if (action === "用当前筛选更新") confirmUpdate();
    await screen.findByText("合集已变化，请重新选择");
    expect(sent("collections_update")).toHaveLength(0);
    expect(sent("collections_delete")).toHaveLength(0);
    expect(sent("collections_move")).toHaveLength(0);
    expect(screen.queryByRole("dialog")).toBeNull();
    await screen.findByTitle(rows[0].name);
  },
);

test("合集复核途中刷新使确认失效，迟到目录不能完成写入", async () => {
  let release!: () => void;
  let calls = 0;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  const { sent } = setup({
    invoke(name) {
      if (name !== "collections_list") return;
      const rows = [savedRow(4, "目标")];
      return ++calls === 2 ? pending.then(() => rows) : rows;
    },
  });
  openCollections();
  await screen.findByTitle("目标");
  collectionMenu("目标", "用当前筛选更新");
  confirmUpdate();
  await waitFor(() => expect(calls).toBe(2));
  await act(async () => {
    await emitMockEvent(EVENTS.libraryChanged, {
      added: [],
      updated: [],
      removed: [],
      reset: true,
    });
  });
  await waitFor(() => expect(calls).toBeGreaterThan(2));
  await act(async () => release());
  await screen.findByText("合集已变化，请重新选择");
  expect(sent("collections_update")).toHaveLength(0);
});

test("删除选中合集清理当前和后退快照，原搜索保留，后来同号也不再关联", async () => {
  const { sent } = setup();
  fireEvent.change(search(), { target: { value: "系列 A" } });
  await waitFor(() =>
    expect(sent("library_query").at(-1)).toMatchObject({ text: "系列 A" }),
  );
  await savedCollection("应该解除");
  openCollections();
  await screen.findByTitle("应该解除");
  collectionMenu("应该解除", "删除合集");
  fireEvent.click(button("删除"));
  await screen.findByText(/即可创建智能合集/);
  expect(sent("collections_delete")).toEqual([{ id: 1 }]);
  fireEvent.mouseDown(window, { button: 3 });
  expect(search()).toHaveProperty("value", "系列 A");
  await saveShelf();
  expect(readScene().collectionId).toBeUndefined();
});

test("旧更新回执不能重新关联后来切换的合集", () => {
  const shelf = renderHook(useLibraryFilters);
  const state = { query: defaultLibraryQuery, tags: [], ready: true };
  act(() =>
    shelf.result.current.restoreSnapshot({ ...state, collectionId: 22 }),
  );
  const acknowledge = shelf.result.current.associate;
  act(() =>
    shelf.result.current.restoreSnapshot({ ...state, collectionId: 23 }),
  );
  act(() => acknowledge(22));
  expect(shelf.result.current.snapshot.collectionId).toBe(23);
});

test("同词刷新后旧键盘序号失效，新候选要重新选择", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const onChange = vi.fn();
  const setTag = vi.fn();
  function suggestions(tag: TagDto): SearchAssist {
    return {
      suggestions: [{ tag, matchedAlias: null, workCount: tag.workCount }],
      related: [],
    };
  }
  const spy = vi
    .spyOn(commands, "searchAssist")
    .mockResolvedValueOnce(suggestions(author))
    .mockResolvedValueOnce(
      suggestions({ ...author, id: 7, name: "示例新作者" }),
    );
  const field = (refresh: number) => (
    <LibrarySearch
      value="示"
      refresh={refresh}
      defaultExpand
      setOverride={vi.fn()}
      onChange={onChange}
      setTag={setTag}
    />
  );
  const { rerender } = render(field(0));
  const input = search();
  fireEvent.focus(input);
  await advance(150);
  fireEvent.keyDown(input, { key: "ArrowDown" });
  expect(input.getAttribute("aria-activedescendant")).toBeTruthy();
  rerender(field(1));
  expect(input.getAttribute("aria-activedescendant")).toBeNull();
  expect(
    screen.queryByRole("button", { name: "排除 作者：示例作者" }),
  ).toBeNull();
  await advance(150);
  expect(button("排除 作者：示例新作者")).toBeTruthy();
  fireEvent.keyDown(input, { key: "Enter" });
  expect(onChange).not.toHaveBeenCalled();
  expect(setTag).not.toHaveBeenCalled();
  fireEvent.click(input);
  fireEvent.keyDown(input, { key: "ArrowDown" });
  fireEvent.keyDown(input, { key: "Enter" });
  expect(onChange).toHaveBeenCalledWith("author:示例新作者");
  expect(spy).toHaveBeenCalledTimes(2);
});

test("搜索按住换词和关闭后连点不命中下层，随后多选编辑仍可正常取消", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const { sent } = setup();
  await advance(0);
  const input = search();
  const at = { bubbles: true, cancelable: true, clientX: 150, clientY: 240 };
  function press(button: Element) {
    fireEvent(button, new MouseEvent("pointerdown", at));
    fireEvent.mouseDown(button, at);
  }
  function release(button: Element) {
    fireEvent(button, new MouseEvent("pointerup", at));
    fireEvent.mouseUp(button, at);
    return fireEvent.click(button, { ...at, detail: 1 });
  }
  fireEvent.input(input, { target: { value: "示" } });
  await advance(155);
  press(button("排除 作者：示例作者"));
  fireEvent.input(input, { target: { value: "个人：待" } });
  await advance(155);
  const changed = button("排除 个人：待读");
  expect(release(changed)).toBe(false);
  expect(input).toHaveProperty("value", "个人：待");
  press(changed);
  expect(release(changed)).toBe(true);
  await advance(10);
  const tile = document.querySelector(".cover-tile[id]")!;
  press(tile);
  expect(release(tile)).toBe(false);
  await advance(550);
  expect(sent("library_query").at(-1)).toMatchObject({
    text: null,
    includeTags: [],
    excludeTags: [3],
  });
  expect(sent("edition_open")).toHaveLength(0);
  expect(screen.queryByRole("dialog")).toBeNull();
  // 固定的清空入口与上一处作者候选不在同一个落点。
  at.clientX = 520;
  const clear = button("删除全部");
  press(clear);
  expect(release(clear)).toBe(true);
  await advance(5);
  const underneath = document.querySelector(".cover-tile[id]")!;
  press(underneath);
  expect(release(underneath)).toBe(false);
  expect(sent("edition_open")).toHaveLength(0);
  expect(screen.queryByRole("dialog")).toBeNull();
  await advance(550);
  for (const id of [1, 2])
    fireEvent.click(document.getElementById("work-" + id)!, { ctrlKey: true });
  const batch = button("批量加 Tag");
  press(batch);
  expect(release(batch)).toBe(true);
  const editor = screen.getByLabelText("Tag 名称");
  fireEvent.keyDown(editor, { key: "Escape" });
  expect(screen.queryByLabelText("Tag 名称")).toBeNull();
  expect(sent("works_add_tag")).toHaveLength(0);
  expect(sent("work_set_rating")).toHaveLength(0);
});

test("常用 Tag 滚动区与更多菜单分开，候选耗尽保留条件区，重新展开可恢复加载", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const options = Array.from({ length: 8 }, (_, i) => ({
    tag: {
      ...author,
      id: i === 7 ? 1 : i + 3,
      name: "长名称" + (i + 1) + "甲".repeat(50),
    },
    count: 35,
  }));
  let fail = true;
  const { sent } = setup({
    invoke(name, payload) {
      if (name !== "library_facets") return;
      if (fail)
        throw {
          code: "library_offline",
          message: "读取常用标签失败",
          retryable: true,
          detail: null,
        } satisfies IpcError;
      const { includeTags } = (payload as { args: LibraryQuery }).args;
      return { ...counts(35), tags: includeTags.length ? [] : options };
    },
  });
  await advance(0);
  fireEvent.click(button("筛选"));
  const region = screen.getByRole("group", { name: "常用 Tag" });
  await advance(220);
  expect(screen.getByText("读取常用标签失败")).toBeTruthy();
  expect(within(region).queryByRole("button")).toBeNull();
  fail = false;
  fireEvent.click(button("筛选"));
  fireEvent.click(button("筛选"));
  await advance(220);
  const next = screen.getByRole("group", { name: "常用 Tag" });
  const trigger = within(next).getByRole("button", {
    name: "更多常用 Tag：更多",
  });
  expect(trigger.closest(".popular-tags")).toBeNull();
  expect(next.querySelectorAll(".popular-tags > button")).toHaveLength(6);
  const first = within(next).getByTitle("作者：" + options[0].tag.name);
  expect(
    first.querySelector(".counted-option-label")?.getAttribute("title"),
  ).toBe(options[0].tag.name);
  fireEvent.click(trigger);
  const last = within(next).getByTitle("作者：" + options[7].tag.name);
  expect(last.closest(".viewport-popover-panel")).toBeTruthy();
  fireEvent.click(last);
  await advance(225);
  expect(sent("library_query").at(-1)).toMatchObject({ includeTags: [1] });
  expect(screen.getByRole("group", { name: "常用 Tag" })).toBe(next);
  expect(within(next).getByText("暂无常用 Tag")).toBeTruthy();
  expect(screen.queryByRole("dialog", { name: "更多常用 Tag" })).toBeNull();
  fireEvent.click(button("删除全部"));
  await advance(220);
  expect(
    within(next).getByRole("button", { name: "更多常用 Tag：更多" }),
  ).toBeTruthy();
});

test.each([false, true])(
  "候选刷新卸载焦点按钮时恢复输入，外部焦点不被抢走，叠加 %s",
  async (extra) => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const onChange = vi.fn(),
      setTag = vi.fn();
    vi.spyOn(commands, "searchAssist").mockImplementation(async () => ({
      suggestions: [
        { tag: author, matchedAlias: null, workCount: author.workCount },
      ],
      related: [],
    }));
    function field(refresh: number) {
      return (
        <>
          <LibrarySearch
            value="示"
            override={false}
            setOverride={vi.fn()}
            defaultExpand
            onChange={onChange}
            setTag={setTag}
            refresh={refresh}
          />
          <button type="button">外部操作</button>
        </>
      );
    }
    const { rerender } = render(field(0));
    const input = search();
    async function focusCandidate() {
      act(() => input.focus());
      fireEvent.click(input);
      if (extra) {
        fireEvent.click(button("叠加 Tag"));
        fireEvent.input(input, { target: { value: "作者：示" } });
      }
      await advance(155);
      const candidate = button("包含 作者：示例作者");
      act(() => candidate.focus());
      expect(document.activeElement).toBe(candidate);
    }
    await focusCandidate();
    rerender(field(1));
    expect(document.activeElement === input).toBe(true);
    await advance(155);
    expect(button("包含 作者：示例作者")).toBeTruthy();
    fireEvent.keyDown(input, { key: "Escape" });
    expect(input.getAttribute("aria-expanded")).toBe("false");
    expect(input).toHaveProperty("value", "示");
    await focusCandidate();
    const outside = button("外部操作");
    act(() => outside.focus());
    rerender(field(2));
    await advance(155);
    expect(document.activeElement === outside).toBe(true);
    expect(input.getAttribute("aria-expanded")).toBe("false");
    expect(input).toHaveProperty("value", "示");
    expect(onChange).not.toHaveBeenCalled();
    expect(setTag).not.toHaveBeenCalled();
  },
);

test.each(["取消", "Escape", "侧键"])(
  "叠加临时词组合中经 %s 退出，迟到组合不提交，下一次正常输入生效",
  async (way) => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    localStorage.setItem(
      samplePrefix + "libraryQuery",
      JSON.stringify({ text: "000", formats: ["zip"] }),
    );
    const { sent } = setup();
    await advance(0);
    const input = search();
    act(() => input.focus());
    fireEvent.click(button("只搜原词"));
    await advance(250);
    const start = sent("library_query").length;
    fireEvent.click(button("叠加 Tag"));
    fireEvent.compositionStart(input);
    fireEvent.input(input, {
      target: { value: "zuo" },
      isComposing: true,
      inputType: "insertCompositionText",
    });
    await advance(215);
    expect(input).toHaveProperty("value", "zuo");
    if (way === "取消") fireEvent.click(button("取消"));
    else if (way === "Escape") fireEvent.keyDown(input, { key: "Escape" });
    else fireEvent.mouseDown(window, { button: 3 });
    expect(input).toHaveProperty("value", "000");
    fireEvent.input(input, {
      target: { value: "作者" },
      isComposing: true,
      inputType: "insertCompositionText",
    });
    fireEvent.compositionEnd(input, { target: { value: "作者" } });
    act(() => input.blur());
    await advance(255);
    expect(input).toHaveProperty("value", "000");
    expect(sent("library_query")).toHaveLength(start);
    expect(sent("library_query").at(-1)).toMatchObject({
      text: "000",
      formats: ["zip"],
      expandAliases: false,
    });
    act(() => input.focus());
    fireEvent.input(input, {
      target: { value: "000作者" },
      isComposing: false,
      inputType: "insertText",
    });
    await advance(255);
    expect(sent("library_query")).toHaveLength(start + 1);
    expect(sent("library_query").at(-1)).toMatchObject({
      text: "000作者",
      formats: ["zip"],
      expandAliases: true,
    });
    fireEvent.compositionStart(input);
    fireEvent.input(input, {
      target: { value: "正常" },
      isComposing: true,
      inputType: "insertCompositionText",
    });
    fireEvent.compositionEnd(input, { target: { value: "正常" } });
    await advance(255);
    expect(sent("library_query").at(-1)).toMatchObject({ text: "正常" });
  },
);

test.each([155, 265])(
  "末词精确转换前手动切模式优先于前词，%i ms 包含排除及保存一致",
  async (delay) => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const text = 'title:"甲 乙"';
    localStorage.setItem(
      samplePrefix + "libraryQuery",
      JSON.stringify({ text, formats: ["zip"] }),
    );
    const { sent } = setup();
    await advance(0);
    const input = search();
    act(() => input.focus());
    fireEvent.input(input, { target: { value: text + " 作者：示" } });
    await advance(delay);
    fireEvent.click(button("只搜原词"));
    fireEvent.click(button("排除 作者：示例作者"));
    await advance(245);
    const expected = {
      text,
      formats: ["zip"],
      excludeTags: [1],
      includeTags: [],
      expandAliases: false,
    };
    expect(sent("library_query").at(-1)).toMatchObject(expected);
    saveCollection("先排除");
    await advance(5);
    expect(sent("collections_create")).toEqual([
      { name: "先排除", query: expect.objectContaining(expected) },
    ]);
    fireEvent.input(input, { target: { value: text + " 作者：示" } });
    await advance(delay);
    fireEvent.click(button("只搜原词"));
    fireEvent.click(button("默认搜索"));
    fireEvent.click(button("包含 作者：示例作者"));
    await advance(245);
    const included = {
      ...expected,
      includeTags: [1],
      excludeTags: [],
      expandAliases: true,
    };
    expect(sent("library_query").at(-1)).toMatchObject(included);
    fireEvent.click(button("更新合集"));
    await advance(5);
    confirmUpdate();
    await advance(5);
    expect(sent("collections_update")).toEqual([
      { id: 1, query: expect.objectContaining(included) },
    ]);
    expect(localStorage.getItem(samplePrefix + "search.expandIp")).toBeNull();
  },
);

test.each([false, true])(
  "前词尾空白保留已有模式，本库默认扩展 %s，恢复默认尊重显式选择",
  async (preference) => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    writeUiPref("search.expandIp", preference ? "true" : "false");
    const text = 'title:"甲 乙"';
    const query = {
      ...defaultLibraryQuery,
      text: text + "   ",
      expandAliases: !preference,
    };
    const item = {
      id: 15,
      name: "尾空格",
      query,
      tags: [],
      seriesName: null,
      missingTags: [],
      count: 1,
    };
    const { sent } = setup({
      invoke: (name) => (name === "collections_list" ? [item] : undefined),
    });
    await advance(0);
    openCollections();
    await advance(5);
    fireEvent.click(screen.getByTitle(item.name));
    await advance(10);
    expect(sent("library_query").at(-1)).toMatchObject(query);
    const input = search();
    fireEvent.input(input, { target: { value: query.text + "作者：示" } });
    await advance(265);
    fireEvent.click(button("包含 作者：示例作者"));
    await advance(225);
    expect(sent("library_query").at(-1)).toMatchObject({
      text,
      includeTags: [1],
      expandAliases: !preference,
    });
    expect(button("更新合集").title).toContain(item.name);
    await saveShelf();
    expect(readScene()).toMatchObject({
      collectionId: 15,
      aliasOverride: !preference,
    });
    fireEvent.input(input, { target: { value: text + " 作者：示" } });
    await advance(165);
    fireEvent.click(button("默认搜索"));
    fireEvent.click(button("排除 作者：示例作者"));
    await advance(225);
    expect(sent("library_query").at(-1)).toMatchObject({
      text,
      excludeTags: [1],
      expandAliases: preference,
    });
    await saveShelf();
    expect(readScene().aliasOverride).toBeUndefined();
    expect(localStorage.getItem(samplePrefix + "search.expandIp")).toBe(
      String(preference),
    );
  },
);

test.each([155, 265])(
  "末词转条件的 %i ms 前后退各两步只重放真实前词和模式",
  async (delay) => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const text = "000";
    localStorage.setItem(
      samplePrefix + "libraryQuery",
      JSON.stringify({ text, formats: ["zip"] }),
    );
    const { sent } = setup();
    await advance(5);
    const input = search();
    act(() => input.focus());
    fireEvent.click(button("只搜原词"));
    await advance(5);
    fireEvent.input(input, { target: { value: text + " 作者：示" } });
    await advance(delay);
    fireEvent.click(button("包含 作者：示例作者"));
    await advance(210);
    const start = sent("library_query").length;
    for (const side of [3, 3, 4, 4]) {
      fireEvent.mouseDown(window, { button: side });
      await advance(250);
    }
    const base = {
      ...defaultLibraryQuery,
      text,
      formats: ["zip"],
      expandAliases: false,
    };
    expect(sent("library_query").slice(start)).toEqual([
      base,
      { ...base, expandAliases: true },
      base,
      { ...base, includeTags: [1] },
    ]);
  },
);

test("多次实际停顿的中间查询仍可往返", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  localStorage.setItem(
    samplePrefix + "libraryQuery",
    JSON.stringify({ text: "000" }),
  );
  const { sent } = setup({ count: 180 });
  await advance(5);
  const input = search();
  act(() => input.focus());
  fireEvent.click(button("只搜原词"));
  await advance(5);
  const names = ["000 ", "000 作者：", "000 作者：示"];
  for (const value of names) {
    fireEvent.input(input, { target: { value } });
    await advance(255);
  }
  fireEvent.click(button("排除 作者：示例作者"));
  await advance(230);
  for (const [text, expandAliases] of [
    ["000", false],
    [names[1], true],
    [names[0], true],
    ["000", false],
    ["000", true],
  ] as const) {
    fireEvent.mouseDown(window, { button: 3 });
    await advance(230);
    expect(sent("library_query").at(-1)).toMatchObject({
      text,
      expandAliases,
      excludeTags: [],
    });
  }
});

test("外部清空后重新粘贴同前词，不继承上次临时保存的原词模式", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  localStorage.setItem(
    samplePrefix + "libraryQuery",
    JSON.stringify({ text: "000" }),
  );
  const { sent } = setup();
  await advance(5);
  const input = search();
  act(() => input.focus());
  fireEvent.click(button("只搜原词"));
  await advance(5);
  fireEvent.input(input, { target: { value: "000 作者：示" } });
  await advance(230);
  fireEvent.click(button("删除全部"));
  await advance(5);
  expect(input).toHaveProperty("value", "");
  fireEvent.input(input, { target: { value: "000 作者：示" } });
  await advance(235);
  fireEvent.click(button("包含 作者：示例作者"));
  await advance(5);
  expect(sent("library_query").at(-1)).toMatchObject({
    text: "000",
    expandAliases: true,
    includeTags: [1],
  });
});
