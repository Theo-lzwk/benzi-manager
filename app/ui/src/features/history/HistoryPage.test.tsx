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
import { App } from "../../App";
import {
  commands,
  coverUrl,
  type HistoryArgs,
  type HistoryEntry,
  type HistoryPage as HistoryPageData,
} from "../../ipc";
import { createLibraryMock } from "../../mocks/libraryMock";
import { writeUiPref } from "../../state/uiPrefs";
import { HistoryPage } from "./HistoryPage";
import { historyGroups, readingDuration, readingTime } from "./historyDates";

let lifetime: AbortController;

beforeEach(() => {
  lifetime = new AbortController();
});

afterEach(() => {
  cleanup();
  clearMocks();
  lifetime.abort();
  vi.useRealTimers();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
  localStorage.clear();
});

function entry(
  sessionId: number,
  changes: Partial<HistoryEntry> = {},
): HistoryEntry {
  const endedAt = Date.now();
  return {
    sessionId,
    editionId: 1,
    workId: 1,
    title: `示例阅读 ${sessionId}`,
    coverRev: "0123abcd",
    startedAt: endedAt - 35_000,
    endedAt,
    startPage: 0,
    endPage: 5,
    maxPage: 5,
    pageCount: 20,
    pagesTurned: 5,
    available: true,
    ...changes,
  };
}

test("历史封面随偏好切换完整与裁切样式", async () => {
  writeUiPref("coverFit", "contain");
  mockIPC(
    () => ({ entries: [entry(1)], next: null }) satisfies HistoryPageData,
  );
  render(<HistoryPage openViewer={() => {}} openDetail={() => {}} />);
  const row = await screen.findByRole("button", {
    name: "继续阅读 示例阅读 1",
  });
  const cover = row.querySelector(".history-cover");
  expect(cover?.querySelector(".cover-picture")).toBeTruthy();
  expect(cover?.classList.contains("cover-fit-contain")).toBe(true);
  act(() => writeUiPref("coverFit", "crop"));
  await waitFor(() =>
    expect(row.querySelector(".cover-fit-crop")).toBeTruthy(),
  );
});

test.each([
  ["volume_offline", "磁盘未连接"],
  ["root_missing", "找不到资料库根目录"],
  ["missing", "文件已不在原位置"],
] as const)(
  "历史条目显示 %s 的原因，缺失字段和 null 都没有原因提示",
  async (unavailable, label) => {
    mockIPC(
      () =>
        ({
          entries: [
            entry(1, { available: false, unavailable }),
            entry(2),
            entry(3, { unavailable: null }),
          ],
          next: null,
        }) satisfies HistoryPageData,
    );
    const openViewer = vi.fn();
    render(<HistoryPage openViewer={openViewer} openDetail={() => {}} />);
    const blocked = await screen.findByRole("button", {
      name: "继续阅读 示例阅读 1",
      description: new RegExp(label, "u"),
    });
    expect(blocked.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(blocked);
    expect(openViewer).not.toHaveBeenCalled();
    for (const id of [2, 3]) {
      const available = screen.getByRole("button", {
        name: `继续阅读 示例阅读 ${id}`,
      });
      expect(available.getAttribute("aria-disabled")).toBeNull();
      expect(
        document.getElementById(
          available.getAttribute("aria-describedby") ?? "",
        )?.textContent,
      ).not.toContain(label);
      fireEvent.click(available);
    }
    expect(openViewer).toHaveBeenCalledTimes(2);
  },
);

test("开发 mock 的历史分为三天，离线作品的记录可删除", async () => {
  mockIPC(createLibraryMock(20, lifetime.signal));
  const list = () => commands.historyList({ before: null, limit: 50 });
  const { entries } = await list();
  expect(entries.map(({ workId }) => workId)).toEqual([1, 2, 13]);
  expect(historyGroups(entries)).toHaveLength(3);
  expect(entries.map(({ available }) => available)).toEqual([
    true,
    true,
    false,
  ]);
  await commands.historyDelete({ sessionIds: [entries[2].sessionId] });
  expect((await list()).entries).toEqual(entries.slice(0, 2));
  await commands.historyClear();
  expect((await list()).entries).toEqual([]);
});

test("固定本地时区下按今天、昨天、本年日期和跨年日期分组", () => {
  vi.stubEnv("TZ", "Asia/Tokyo");
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date("2026-12-05T15:05:00Z"));
  const entries = [
    entry(1, { endedAt: Date.parse("2026-12-05T15:04:00Z") }),
    entry(2, { endedAt: Date.parse("2026-12-05T14:50:00Z") }),
    entry(3, { endedAt: Date.parse("2026-12-03T12:40:00Z") }),
    entry(4, { endedAt: Date.parse("2026-12-02T15:01:00Z") }),
    entry(5, { endedAt: Date.parse("2025-12-02T15:10:00Z") }),
  ];
  expect(
    historyGroups(entries).map(({ label, entries }) => [
      label,
      entries.map(({ sessionId }) => sessionId),
    ]),
  ).toEqual([
    ["今天", [1]],
    ["昨天", [2]],
    ["12 月 3 日（周四）", [3, 4]],
    ["2025 年 12 月 3 日（周三）", [5]],
  ]);
  expect(
    readingTime(
      entry(6, {
        startedAt: Date.parse("2026-12-03T12:05:00Z"),
        endedAt: Date.parse("2026-12-03T12:40:00Z"),
      }),
    ),
  ).toBe("21:40");
});

test.each([
  [35, "不到 1 分钟"],
  [60, "1 分钟"],
  [2100, "35 分钟"],
  [3600, "1 小时"],
  [5460, "1 小时 31 分钟"],
] as const)("阅读时长 %i 秒显示为 %s", (seconds, label) => {
  expect(
    readingDuration(entry(1, { startedAt: 0, endedAt: seconds * 1000 })),
  ).toBe(label);
});

test("滚到底按 50 条游标分页，继续阅读、右键详情、删除与确认清除全部", async () => {
  const startedAt = new Date();
  startedAt.setHours(9, 17, 0, 0);
  const first = entry(5, {
    startedAt: startedAt.getTime(),
    endedAt: startedAt.getTime() + 25 * 60_000,
  });
  const unavailable = entry(4, { available: false });
  const next = { endedAt: unavailable.endedAt, id: unavailable.sessionId };
  const openViewer = vi.fn();
  const openDetail = vi.fn();
  const invoke = vi.fn((name, payload) => {
    if (name === "history_list") {
      const { before } = (payload as { args: HistoryArgs }).args;
      return before
        ? { entries: [entry(3), entry(2)], next: null }
        : ({ entries: [first, unavailable], next } satisfies HistoryPageData);
    }
    if (name === "history_delete" || name === "history_clear") return null;
    throw new Error(name);
  });
  mockIPC(invoke);
  render(<HistoryPage openViewer={openViewer} openDetail={openDetail} />);
  const read = await screen.findByRole("button", {
    name: `继续阅读 ${first.title}`,
  });
  const blocked = screen.getByRole("button", {
    name: `继续阅读 ${unavailable.title}`,
  });
  expect(invoke).toHaveBeenCalledWith("history_list", {
    args: { before: null, limit: 50 },
  });
  expect(blocked.getAttribute("aria-disabled")).toBe("true");
  const row = within(read.closest("li")!);
  expect(row.getByText("09:42").getAttribute("datetime")).toBe(
    new Date(first.endedAt).toISOString(),
  );
  expect(row.getByText("阅读 25 分钟")).toBeTruthy();
  expect(row.getByText(/第 6 \/ 20 页/u)).toBeTruthy();
  expect(row.queryByRole("button", { name: /记录操作/u })).toBeNull();
  expect(
    within(blocked.closest("li")!).getByText("阅读不到 1 分钟"),
  ).toBeTruthy();
  expect(read.querySelector("img")?.getAttribute("src")).toBe(
    coverUrl(first.editionId, first.coverRev!),
  );
  fireEvent.click(blocked);
  expect(openViewer).not.toHaveBeenCalled();
  fireEvent.click(read);
  expect(openViewer).toHaveBeenCalledWith(first.editionId, first.title);

  const region = screen.getByRole("region", { name: "阅读历史" });
  // 滚动监听在渲染后的 effect 里挂上，慢机器上要重试滚动直到发出第二页请求。
  await waitFor(() => {
    fireEvent.scroll(region);
    expect(invoke).toHaveBeenCalledWith("history_list", {
      args: { before: next, limit: 50 },
    });
  });
  const later = await screen.findByRole("button", {
    name: "继续阅读 示例阅读 3",
  });
  expect(screen.getAllByRole("heading", { name: "今天" })).toHaveLength(1);

  fireEvent.contextMenu(blocked, { clientX: 20, clientY: 20 });
  fireEvent.click(screen.getByRole("menuitem", { name: "作品详情" }));
  expect(openDetail).toHaveBeenCalledWith(unavailable.workId);
  fireEvent.contextMenu(later, { clientX: 20, clientY: 20 });
  await act(async () =>
    fireEvent.click(screen.getByRole("menuitem", { name: "删除这条记录" })),
  );
  expect(invoke).toHaveBeenCalledWith("history_delete", {
    args: { sessionIds: [3] },
  });
  const { styles } = await vi.importActual<{ styles: string }>(
    "../../styles/loadCss.mjs",
  );
  render(<style>{styles}</style>);
  const remove = row.getByRole("button", { name: "删除" });
  expect(remove.title).toBe("删除");
  const meta = row.getByText("阅读 25 分钟").closest(".history-meta")!;
  expect(remove.parentElement).toBe(meta);
  expect(getComputedStyle(meta).alignItems).toBe("center");
  expect(getComputedStyle(meta).flexWrap).toBe("nowrap");
  expect(getComputedStyle(meta).gap).toBe("2px 12px");
  const size = getComputedStyle(remove);
  expect(size.width).toBe("22px");
  expect(size.height).toBe("22px");
  expect(size.minWidth).toBe("22px");
  expect(size.minHeight).toBe("22px");
  const icon = remove.querySelector("svg");
  expect(icon?.dataset.icon).toBe("trash");
  expect(icon?.getAttribute("width")).toBe("14");
  expect(icon?.getAttribute("height")).toBe("14");
  await act(async () => fireEvent.click(remove));
  expect(invoke).toHaveBeenCalledWith("history_delete", {
    args: { sessionIds: [first.sessionId] },
  });
  expect(
    screen.queryByRole("button", { name: `继续阅读 ${first.title}` }),
  ).toBeNull();
  expect(openViewer).toHaveBeenCalledTimes(1);
  expect(
    within(blocked.closest("li")!).getByRole("button", { name: "删除" }),
  ).toHaveProperty("disabled", false);
  act(() => blocked.focus());
  await act(async () => fireEvent.keyDown(blocked, { key: "Delete" }));
  expect(invoke).toHaveBeenCalledWith("history_delete", {
    args: { sessionIds: [unavailable.sessionId] },
  });
  expect(
    screen.queryByRole("button", { name: `继续阅读 ${unavailable.title}` }),
  ).toBeNull();

  const clear = screen.getByRole("button", { name: "清除全部" });
  fireEvent.click(clear);
  fireEvent.click(
    within(screen.getByRole("dialog", { name: "清除全部阅读历史" })).getByRole(
      "button",
      { name: "取消" },
    ),
  );
  expect(invoke.mock.calls.some(([name]) => name === "history_clear")).toBe(
    false,
  );
  fireEvent.click(clear);
  await act(async () =>
    fireEvent.click(
      within(
        screen.getByRole("dialog", { name: "清除全部阅读历史" }),
      ).getByRole("button", { name: "清除全部" }),
    ),
  );
  expect(invoke).toHaveBeenCalledWith("history_clear", {});
  expect(screen.getByRole("heading", { name: "还没有阅读记录" })).toBeTruthy();
});

test.each([false, true])(
  "关闭阅读器保存完成后重新获取当前页面，历史=%s",
  async (history) => {
    const record = entry(1);
    const mock = createLibraryMock(3, lifetime.signal);
    let finishSave: (() => void) | undefined;
    const invoke = vi.fn((name, payload) => {
      if (name === "history_list") return { entries: [record], next: null };
      if (name === "progress_set")
        return new Promise((resolve) => {
          finishSave = () => resolve(null);
        });
      return mock(name, payload);
    });
    mockIPC(invoke, { shouldMockEvents: true });
    vi.spyOn(HTMLImageElement.prototype, "decode").mockResolvedValue(undefined);
    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "资料库" }));
    if (history) {
      fireEvent.click(screen.getByRole("button", { name: "阅读历史" }));
      fireEvent.click(
        await screen.findByRole("button", { name: `继续阅读 ${record.title}` }),
      );
    } else {
      fireEvent.click(await screen.findByText("サンプル作品 00001"));
      const detail = await screen.findByRole("dialog", { name: "作品摘要" });
      fireEvent.click(
        await within(detail).findByRole("button", { name: "阅读" }),
      );
    }
    const viewer = within(
      await screen.findByRole("dialog", { name: "查看器" }),
    );
    expect(invoke).toHaveBeenCalledWith("edition_open", {
      args: { editionId: 1 },
    });
    expect(await viewer.findByRole("slider")).toBeTruthy();
    const query = history ? "history_list" : "library_query";
    const calls = () =>
      invoke.mock.calls.filter(([name]) => name === query).length;
    const before = calls();
    await act(async () =>
      fireEvent.click(viewer.getByRole("button", { name: "关闭" })),
    );
    expect(finishSave).toBeDefined();
    expect(calls()).toBe(before);
    await act(async () => finishSave?.());
    await waitFor(() => expect(calls()).toBeGreaterThan(before));
  },
);

test("07 桌面阅读历史操作行在删除左侧提供 article 详情按钮，覆盖长标题、同作品多条、不可用和分页末尾", async () => {
  const longTitle = "超长合成标题".repeat(16);
  const first = entry(101, {
    workId: 501,
    editionId: 901,
    endPage: 12,
    title: longTitle,
  });
  const duplicateWork = entry(102, {
    workId: 501,
    editionId: 902,
    endPage: 3,
    title: longTitle,
  });
  const unavailable = entry(103, {
    workId: 502,
    editionId: 903,
    endPage: 7,
    available: false,
    unavailable: "missing",
    title: "已移除合成作品",
  });
  const tailEntry = entry(104, {
    workId: 503,
    editionId: 904,
    endPage: 18,
    title: "第二页末尾作品",
  });
  const next = { endedAt: unavailable.endedAt, id: unavailable.sessionId };
  const openViewer = vi.fn();
  const openDetail = vi.fn();
  const invoke = vi.fn((name, payload) => {
    if (name === "history_list") {
      const { before } = (payload as { args: HistoryArgs }).args;
      return before
        ? { entries: [tailEntry], next: null }
        : ({
            entries: [first, duplicateWork, unavailable],
            next,
          } satisfies HistoryPageData);
    }
    if (name === "history_delete") return null;
    throw new Error(name);
  });
  mockIPC(invoke);
  render(<HistoryPage openViewer={openViewer} openDetail={openDetail} />);
  const { styles } = await vi.importActual<{ styles: string }>(
    "../../styles/loadCss.mjs",
  );
  render(<style>{styles}</style>);

  const rows = await screen.findAllByRole("listitem");
  expect(rows).toHaveLength(3);

  // 检查首行：详情按钮在垃圾桶左侧，同级独立不嵌套在 .history-read 内，使用 article 图标且无 danger 类
  const firstRow = rows[0];
  const readBtn = firstRow.querySelector<HTMLButtonElement>(".history-read")!;
  const meta = firstRow.querySelector<HTMLElement>(".history-meta")!;
  const detailBtn = within(meta).getByRole("button", { name: "查看作品详情" });
  const deleteBtn = within(meta).getByRole("button", { name: "删除" });
  expect(readBtn.contains(detailBtn)).toBe(false);
  expect(detailBtn.title).toBe("查看作品详情");
  expect(detailBtn.classList.contains("history-detail")).toBe(true);
  expect(detailBtn.classList.contains("danger")).toBe(false);
  expect(deleteBtn.classList.contains("danger")).toBe(true);
  expect(
    Boolean(
      detailBtn.compareDocumentPosition(deleteBtn) &
      Node.DOCUMENT_POSITION_FOLLOWING,
    ),
  ).toBe(true);
  const articleSvg = detailBtn.querySelector("svg");
  expect(articleSvg?.dataset.icon).toBe("article");
  expect(articleSvg?.getAttribute("width")).toBe("14");
  expect(articleSvg?.getAttribute("height")).toBe("14");
  expect(getComputedStyle(detailBtn).flexShrink).toBe("0");

  // 点击首条与同作品第二条历史，均准确传递 workId（不是 sessionId/editionId/endPage），不触发阅读或删除
  fireEvent.click(detailBtn);
  expect(openDetail).toHaveBeenLastCalledWith(501);
  fireEvent.click(
    within(rows[1]).getByRole("button", { name: "查看作品详情" }),
  );
  expect(openDetail).toHaveBeenLastCalledWith(501);

  // 不可用作品：继续阅读不可点，但详情按钮可点击并传准确 workId
  const unavailableDetail = within(rows[2]).getByRole("button", {
    name: "查看作品详情",
  }) as HTMLButtonElement;
  expect(unavailableDetail.disabled).toBe(false);
  fireEvent.click(unavailableDetail);
  expect(openDetail).toHaveBeenLastCalledWith(502);

  // 分页末尾第二页的条目同样可点击直达详情
  fireEvent.click(screen.getByRole("button", { name: "加载更多" }));
  const tailRead = await screen.findByRole("button", {
    name: "继续阅读 第二页末尾作品",
  });
  fireEvent.click(
    within(tailRead.closest("li")!).getByRole("button", {
      name: "查看作品详情",
    }),
  );
  expect(openDetail).toHaveBeenLastCalledWith(503);
  expect(openDetail).toHaveBeenCalledTimes(4);
  expect(openViewer).not.toHaveBeenCalled();
  expect(invoke).not.toHaveBeenCalledWith("history_delete", expect.anything());
});

test("07 桌面从阅读历史点详情直达完整详情页（不经摘要），返回恢复分组与滚动位置", async () => {
  const mock = createLibraryMock(5, lifetime.signal);
  const now = Date.now();
  const yesterday = now - 24 * 60 * 60 * 1000;
  const pageEntries = [
    entry(201, {
      workId: 1,
      editionId: 1,
      title: "サンプル作品 00001",
      endedAt: now,
    }),
    entry(202, {
      workId: 2,
      editionId: 2,
      title: "サンプル作品 00002",
      endedAt: yesterday,
    }),
  ];
  const invoke = vi.fn((name, payload) => {
    if (name === "history_list")
      return { entries: pageEntries, next: null } satisfies HistoryPageData;
    return mock(name, payload);
  });
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "阅读历史" }));
  await screen.findByRole("heading", { name: "今天" });
  expect(screen.getByRole("heading", { name: "昨天" })).toBeTruthy();

  const historyRegion = screen.getByRole("region", { name: "阅读历史" });
  Object.defineProperty(historyRegion, "scrollTop", {
    value: 240,
    writable: true,
    configurable: true,
  });
  fireEvent.scroll(historyRegion);

  // 点第二条历史的详情按钮 -> 直接进入完整详情页（无“作品摘要”抽屉、不打开阅读器、不删除）
  const detailButtons = screen.getAllByRole("button", { name: "查看作品详情" });
  fireEvent.click(detailButtons[1]);
  await screen.findByRole("button", { name: "返回" });
  expect(screen.queryByRole("dialog", { name: "作品摘要" })).toBeNull();
  expect(screen.queryByRole("dialog", { name: "查看器" })).toBeNull();
  expect(invoke).toHaveBeenCalledWith("work_get", { args: { workId: 2 } });
  expect(invoke).not.toHaveBeenCalledWith("history_delete", expect.anything());

  // 返回后恢复阅读历史原分组与滚动位置
  fireEvent.click(screen.getByRole("button", { name: "返回" }));
  await screen.findByRole("heading", { name: "今天" });
  expect(screen.getByRole("heading", { name: "昨天" })).toBeTruthy();
  const restored = screen.getByRole("region", { name: "阅读历史" });
  await waitFor(() => expect(restored.scrollTop).toBe(240));
});
