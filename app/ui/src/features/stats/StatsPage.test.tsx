import { samplePrefix } from "../../mocks/desktop";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../../App";
import type { StatsOverview } from "../../ipc";
import { createLibraryMock, previewCover } from "../../mocks/libraryMock";

let lifetime: AbortController;
const empty: StatsOverview = {
  works: 0,
  editions: 0,
  pages: 0,
  bytes: 0,
  missingEditions: 0,
  formats: [],
  ratings: [],
  tags: [],
  addedByMonth: [],
  reading: { totalMs: 0, sessions: 0, pagesTurned: 0, days: [], topWorks: [] },
};

function mount(data: StatsOverview) {
  lifetime = new AbortController();
  const mock = createLibraryMock(data.works ? 2 : 0, lifetime.signal);
  const invoke = vi.fn((name: string, payload?: Parameters<typeof mock>[1]) => {
    if (name === "stats_overview") return data;
    return mock(name, payload);
  });
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App preview={previewCover} />);
  const nav = within(screen.getByRole("navigation", { name: "主导航" }));
  fireEvent.click(nav.getByRole("button", { name: "文件夹" }));
  const buttons = nav.getAllByRole("button");
  const entry = nav.getByRole("button", { name: "数据统计" });
  // §8.5：数据统计排在「文件夹」组之后。
  expect(buttons.indexOf(entry)).toBeGreaterThan(
    buttons.indexOf(nav.getByRole("button", { name: "文件夹含义" })),
  );
  fireEvent.click(entry);
  return invoke;
}

afterEach(() => {
  lifetime?.abort();
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
  vi.useRealTimers();
  localStorage.clear();
});

test("统计卡片和图表摘要、悬停数值、时区、刷新及打开最常读作品", async () => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(2026, 11, 6, 12));
  vi.spyOn(Date.prototype, "getTimezoneOffset").mockReturnValue(-570);
  const invoke = mount({
    ...empty,
    works: 1234,
    editions: 5,
    pages: 321,
    bytes: 2048,
    missingEditions: 2,
    formats: [{ format: "cbz", editions: 5, bytes: 2048 }],
    ratings: [
      { rating: null, works: 1230 },
      { rating: 9, works: 4 },
    ],
    addedByMonth: [{ month: "2026-12", works: 1234 }],
    reading: {
      totalMs: 65_000,
      sessions: 3,
      pagesTurned: 9,
      days: [{ date: "2026-12-06", ms: 65_000, pagesTurned: 9 }],
      topWorks: [
        {
          workId: 1,
          editionId: 1,
          title: "示例常读作品",
          coverRev: null,
          ms: 65_000,
          sessions: 3,
        },
      ],
    },
  });
  for (const [label, value] of [
    ["作品", "1,234"],
    ["版本", "5"],
    ["页数", "321"],
    ["占用空间", "<0.1 MB"],
    ["失效版本", "2"],
    ["会话数", "3"],
    ["翻页数", "9"],
  ]) {
    const term = await screen.findByText(label, { selector: "dt" });
    expect(term.nextElementSibling?.textContent).toBe(value);
  }
  for (const name of [
    "格式分布，合计 5，最高 CBZ 5",
    "评分分布，合计 1,234，最高 未评分 1,230",
    "按月入库，合计 1,234，最高 2026-12 1,234",
    "最近 90 天阅读时长，合计 1 分 5 秒，最高 2026-12-06 1 分 5 秒",
  ])
    expect(screen.getByRole("img", { name })).toBeTruthy();
  expect(screen.getByTitle("CBZ · 5 个版本 · <0.1 MB")).toBeTruthy();
  expect(screen.getByTitle("2026-12-06 · 1 分 5 秒 · 翻页 9 次")).toBeTruthy();
  expect(
    screen
      .getByRole("img", { name: /^最近 90 天/ })
      .querySelectorAll("[title]"),
  ).toHaveLength(90);
  expect(invoke).toHaveBeenCalledWith("stats_overview", {
    args: { utcOffsetMinutes: 570 },
  });
  expect(screen.getByRole("button", { name: "刷新" }).title).toBe("刷新");
  expect(
    screen.getByRole("button", { name: "刷新" }).querySelector("svg")?.dataset
      .icon,
  ).toBe("refresh");
  const refresh = screen.getByRole("button", { name: "刷新" });
  fireEvent.click(refresh);
  expect(refresh.dataset.spinning).toBe("true");
  fireEvent.animationEnd(refresh.querySelector("svg")!);
  expect(refresh.dataset.spinning).toBe("false");
  await waitFor(() =>
    expect(
      invoke.mock.calls.filter(([name]) => name === "stats_overview"),
    ).toHaveLength(2),
  );
  fireEvent.click(screen.getByRole("button", { name: "示例常读作品" }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("edition_open", {
      args: { editionId: 1 },
    }),
  );
});

test("格式和评分图表的每根柱子都显示类别和数值，包括全部评分档位", async () => {
  const ratings = [
    { rating: null, works: 5 },
    ...Array.from({ length: 10 }, (_, index) => ({
      rating: index + 1,
      works: index + 1,
    })),
  ];
  mount({
    ...empty,
    works: 236,
    editions: 6,
    formats: [
      { format: "folder", editions: 3, bytes: 300 },
      { format: "zip", editions: 2, bytes: 200 },
      { format: "cbz", editions: 1, bytes: 100 },
    ],
    ratings,
  });
  const formats = within(await screen.findByRole("img", { name: /^格式分布/ }));
  for (const [label, value] of [
    ["文件夹", 3],
    ["ZIP", 2],
    ["CBZ", 1],
  ]) {
    const bar = within(formats.getByTitle(new RegExp(`^${label} · `)));
    expect(bar.getByText(label)).toBeTruthy();
    expect(bar.getByText(String(value))).toBeTruthy();
  }
  const scores = within(screen.getByRole("img", { name: /^评分分布/ }));
  for (const { rating, works } of ratings) {
    const label = rating === null ? "未评分" : `${rating} 分`;
    const bar = within(scores.getByTitle(`${label} · ${works} 部作品`));
    expect(bar.getByText(label)).toBeTruthy();
    expect(bar.getByText(String(works))).toBeTruthy();
  }
});

test("统计标签叠加书架条件，侧键往返保留各自查询，恢复偏好后不再回放", async () => {
  const previous = {
    text: "合成搜索",
    includeTags: [3],
    excludeTags: [],
    ratingMin: 8,
    sort: "title",
    descending: false,
  };
  localStorage.setItem(samplePrefix + "libraryQuery", JSON.stringify(previous));
  const tag = {
    id: 1,
    namespace: "personal",
    name: "示例标签",
    workCount: 2,
  } as const;
  const invoke = mount({
    ...empty,
    works: 2,
    tags: [{ namespace: tag.namespace, total: 1, top: [{ tag, count: 2 }] }],
  });
  fireEvent.click(await screen.findByRole("button", { name: "示例标签 2" }));
  const saved = () =>
    JSON.parse(localStorage.getItem(samplePrefix + "libraryQuery") ?? "{}");
  const merged = {
    ...previous,
    includeTags: [...previous.includeTags, tag.id],
  };
  const queries = () =>
    invoke.mock.calls.filter(([name]) => name === "library_query");
  function expectMerged() {
    expect(queries().at(-1)?.[1]).toMatchObject({ args: merged });
    expect(saved()).toMatchObject(merged);
    expect(screen.getByRole("combobox", { name: "搜索作品" })).toHaveProperty(
      "value",
      previous.text,
    );
    for (const label of [
      "包含 个人：待读",
      "包含 个人：示例标签",
      "评分 ≥ 8",
    ]) {
      expect(
        screen.getByRole("button", { name: "移除条件 " + label }),
      ).toBeTruthy();
    }
  }
  await waitFor(expectMerged);
  expect(
    screen.getByRole("button", { name: "资料库" }).getAttribute("aria-current"),
  ).toBe("page");
  fireEvent.mouseDown(window, { button: 3 });
  expect(
    screen
      .getByRole("button", { name: "数据统计" })
      .getAttribute("aria-current"),
  ).toBe("page");
  await waitFor(() => expect(saved()).toMatchObject(previous));
  const beforeForward = queries().length;
  fireEvent.mouseDown(window, { button: 4 });
  expect(
    screen.getByRole("button", { name: "资料库" }).getAttribute("aria-current"),
  ).toBe("page");
  await waitFor(() => {
    expect(queries().length).toBeGreaterThan(beforeForward);
    expectMerged();
  });
  fireEvent.click(screen.getByRole("button", { name: "设置" }));
  await screen.findByRole("heading", { name: "日志" });
  fireEvent.click(screen.getByRole("button", { name: "恢复界面偏好默认值" }));
  fireEvent.click(screen.getByRole("button", { name: "恢复默认值" }));
  expect(localStorage.getItem(samplePrefix + "libraryQuery")).toBeNull();
  fireEvent.mouseDown(window, { button: 3 });
  expect(
    await screen.findByRole("combobox", { name: "搜索作品" }),
  ).toHaveProperty("value", "");
  expect(screen.queryByRole("group", { name: "正在筛选" })).toBeNull();
  expect(saved().includeTags ?? []).toEqual([]);
  fireEvent.mouseDown(window, { button: 4 });
  await screen.findByRole("heading", { name: "日志" });
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  await waitFor(() => {
    expect(queries().at(-1)?.[1]).toMatchObject({
      args: {
        text: null,
        includeTags: [],
        excludeTags: [],
        ratingMin: null,
        sort: "added",
        descending: true,
      },
    });
  });
});

test("空库显示空状态并保留刷新入口", async () => {
  mount(empty);
  expect(
    await screen.findByRole("heading", { name: "资料库暂无统计数据" }),
  ).toBeTruthy();
  expect(screen.getByRole("button", { name: "刷新" })).toBeTruthy();
});
