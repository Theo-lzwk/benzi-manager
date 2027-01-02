import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import App from "./App";
import type {
  LibraryOption,
  LibrarySelection,
  MobileReadingSnapshot,
} from "./api";
import { Navigation, scope } from "./navigation";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  localStorage.clear();
  history.replaceState(null, "", "/");
});

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status });
const back = () => fireEvent(window, new Event("benzi:backPressed"));
const focus = () => fireEvent(window, new Event("focus"));
function delayed() {
  let release!: (response: Response) => void;
  const response = new Promise<Response>((resolve) => {
    release = resolve;
  });
  return {
    response,
    send: async (value: Response) => {
      await act(async () => release(value));
    },
  };
}

// 只替换传输，沿用 MobileLibraries 的导航恢复方式，各库共用 2 号作品。
function start(mode: "admin" | "reader" | "old" | "shelf" = "admin") {
  const session = {
    serverId: "local",
    sessionId: 12,
    userId: 1,
    role: "admin" as const,
    serverName: "测试",
    capabilities: ["integerRatings", "multiLibrary"],
  };
  if (mode !== "old") session.capabilities.push("readingTags");
  const first: LibraryOption = {
    libraryUid: "a",
    name: "画册",
    icon: "book",
    dataGeneration: "1",
    workCount: "1",
    role: mode === "reader" ? "reader" : "admin",
    unavailable: false,
  };
  const second = { ...first, libraryUid: "b", name: "文集" };
  const selection: LibrarySelection = {
    libraryUid: first.libraryUid,
    selectionEpoch: "1",
    libraries: [first, second],
  };
  function resume(library: LibraryOption) {
    const nav = new Navigation();
    nav.start(scope(session, library));
    nav.push({ tab: 0, detail: 2 });
  }
  if (mode !== "shelf") resume(first);
  const state = { name: "海边", automatic: false, added: false };
  function snapshot(): MobileReadingSnapshot {
    const library = selection.libraries.find(
      (item) => item.libraryUid === selection.libraryUid,
    )!;
    const reader = library.role === "reader";
    const size = state.added ? 0 : reader ? 2 : 1;
    return {
      libraryUid: library.libraryUid,
      dataGeneration: library.dataGeneration,
      selectionEpoch: selection.selectionEpoch,
      workId: 2,
      revision: (state.added ? "b" : "a").repeat(32),
      status: "ready",
      issues: [],
      mode: reader ? null : "learning",
      canAutomatic: state.automatic && !reader && !state.added,
      formal: state.added
        ? [
            {
              id: 7,
              name: state.name,
              namespace: "content",
              source: "manual",
              confirmed: true,
            },
          ]
        : [],
      suggestions: [],
      remaining: size,
      counts: size ? { content: size } : {},
      candidates: Array.from({ length: size }, (_, i) => ({
        id: String(i + 1).repeat(32),
        namespace: "content",
        name: reader ? "待确认标签" : state.name,
        targetId: reader ? null : 7,
        rawTags: reader ? [] : ["seaside"],
        pendingIds: [],
        actions: reader ? [] : ["add", "ignore"],
        state: reader ? "clarify" : state.automatic ? "eligible" : "manual",
        singleOnly: false,
        reason: "",
      })),
    };
  }
  const read = vi.fn(async () => json(snapshot()));
  function success() {
    state.added = true;
    return json({ snapshot: snapshot(), applied: "committed", prompts: [] });
  }
  const write = vi.fn<(body: string) => Promise<Response>>(async () =>
    success(),
  );
  const mutations: string[] = [];
  vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
  vi.stubGlobal("innerWidth", 850);
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    if (init.method !== "GET") mutations.push(path);
    if (path.endsWith("/me")) return json(session);
    if (path.endsWith("/libraries")) return json(selection);
    if (path.endsWith("/works/2/reading-tags")) return read();
    if (path.endsWith("/works/2/reading-tags/actions"))
      return write(String(init.body));
    if (path.includes("/works/2?"))
      return json({
        workId: 2,
        kind: "comic",
        title: "合成作品",
        rating: null,
        ratingVersion: 2,
        tags: [],
        series: [],
        notes: null,
        notesUpdatedAt: null,
        suggestions: [{ id: 5, name: "旧建议", namespace: "content" }],
        editions: [
          {
            id: 3,
            name: "卷",
            available: true,
            format: "ZIP",
            pageCount: 3,
            coverRev: "rev",
            adPages: [],
            progress: null,
            mediaProgress: null,
            sizeBytes: 123,
            unavailableReason: null,
          },
        ],
      });
    if (path.includes("/editions/3/pages"))
      return json({
        workId: 2,
        editionId: 3,
        kind: "comic",
        title: "合成作品",
        rev: "rev",
        adPages: [],
        favoritePages: [],
        pageCount: 3,
        currentPage: 0,
        progressUpdatedAt: null,
      });
    if (path.endsWith("/progress")) return json({ applied: true });
    return json({
      items: [
        {
          workId: 2,
          title: "合成作品",
          kind: "comic",
          editionId: 3,
          addedAt: 1,
          rating: null,
          tags: [],
          available: true,
          format: "ZIP",
          pageCount: 3,
          coverRev: "rev",
          progress: null,
          mediaProgress: null,
        },
      ],
      total: 1,
      ratingVersion: 2,
    });
  });
  render(<App />);
  return {
    session,
    selection,
    second,
    state,
    resume,
    snapshot,
    read,
    write,
    mutations,
  };
}

const heading = (count = 1) => "作品自带标签（" + count + "）";
async function expand(count = 1, root: HTMLElement = document.body) {
  const button = await within(root).findByText(heading(count));
  if (button.closest("button")?.getAttribute("aria-expanded") !== "true")
    fireEvent.click(button);
}
async function enter() {
  fireEvent.click(await screen.findByText("开始阅读"));
  await waitFor(() =>
    expect(
      document.querySelector('.viewer .canvas img[alt="第 1 页"]'),
    ).toBeTruthy(),
  );
  const canvas = document.querySelector(".viewer .canvas")!;
  const pointer = { pointerId: 1, clientX: innerWidth / 2, clientY: 40 };
  fireEvent.pointerDown(canvas, pointer);
  fireEvent.pointerUp(canvas, pointer);
  await screen.findByLabelText("页码");
}
async function open() {
  fireEvent.click(await screen.findByRole("button", { name: "标签" }));
  return screen.findByRole("dialog", { name: "阅读标签" });
}

it("旧服务保留原建议，阅读器不探测新接口", async () => {
  const { read, write } = start("old");
  await screen.findByLabelText("采纳 旧建议");
  await enter();
  expect(screen.queryByRole("button", { name: "标签" })).toBeNull();
  expect(read).not.toHaveBeenCalled();
  expect(write).not.toHaveBeenCalled();
});

it("库级读者的两行同名占位均保留，详情和阅读器都不写入", async () => {
  const { mutations } = start("reader");
  await expand(2);
  const rows = screen.getAllByText("待确认标签");
  expect(rows).toHaveLength(2);
  expect(rows.every((row) => !row.closest("button"))).toBe(true);
  expect(screen.queryByLabelText("批量选择")).toBeNull();
  rows.forEach((row) => fireEvent.click(row));
  expect(screen.queryByText("旧建议")).toBeNull();
  await enter();
  const panel = await open();
  await expand(2, panel);
  const items = within(panel).getAllByText("待确认标签");
  expect(items).toHaveLength(2);
  expect(items.every((row) => !row.closest("button"))).toBe(true);
  expect(within(panel).queryByLabelText("批量选择")).toBeNull();
  items.forEach((row) => fireEvent.click(row));
  expect(screen.queryByText("seaside")).toBeNull();
  expect(screen.queryByLabelText(/更多操作 待确认标签/)).toBeNull();
  back();
  expect(screen.queryByRole("dialog", { name: "阅读标签" })).toBeNull();
  expect(mutations).toEqual([]);
});

it.each(["切库", "换服", "降权"])(
  "%s后同号详情先返回，旧的可自动采纳响应迟到不得覆盖或写入",
  async (reason) => {
    const {
      state,
      session,
      selection,
      resume,
      second,
      read,
      snapshot,
      mutations,
    } = start("shelf");
    const errors = vi.spyOn(console, "error");
    const old = delayed();
    state.automatic = true;
    const stale = json(snapshot());
    read.mockReturnValueOnce(old.response);
    fireEvent.click(await screen.findByText("合成作品"));
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    for (const alt of ["封面", "第 1 页"]) {
      expect(screen.getByAltText(alt).getAttribute("src")).toContain(
        "/editions/3/",
      );
    }
    state.automatic = false;
    state.name = "山间";
    if (reason === "切库") {
      selection.libraryUid = second.libraryUid;
      selection.selectionEpoch = "2";
    } else if (reason === "换服") session.serverId = "new";
    else selection.libraries[0].role = "reader";
    resume(
      selection.libraries.find(
        (item) => item.libraryUid === selection.libraryUid,
      )!,
    );
    focus();
    await expand(reason === "降权" ? 2 : 1);
    const next = reason === "降权" ? "待确认标签" : "山间";
    await old.send(stale);
    expect(errors).not.toHaveBeenCalled();
    expect(screen.getAllByText(next)).toHaveLength(reason === "降权" ? 2 : 1);
    expect(screen.queryByText("海边")).toBeNull();
    expect(mutations).toEqual([]);
  },
);

it("已打开阅读菜单时撤回能力，旧入口和旧菜单一并清除", async () => {
  const { session, read, write } = start();
  await screen.findByText(heading());
  await enter();
  const panel = await open();
  await expand(1, panel);
  expect(screen.getAllByText(heading())).toHaveLength(1);
  fireEvent.click(within(panel).getByLabelText("更多操作 海边"));
  await within(panel).findByText(/seaside/);
  const calls = read.mock.calls.length;
  session.capabilities = ["integerRatings", "multiLibrary"];
  focus();
  await waitFor(() => expect(panel.isConnected).toBe(false));
  await screen.findByLabelText("采纳 旧建议");
  expect(screen.queryByText(/seaside|作品自带标签/)).toBeNull();
  expect(read).toHaveBeenCalledTimes(calls);
  expect(write).not.toHaveBeenCalled();
});

it("自动请求未完成时前台复核不重复提交，阅读器重入使用已加入结果", async () => {
  const { state, write, snapshot, read } = start("shelf");
  state.automatic = true;
  const pending = delayed();
  write.mockReturnValueOnce(pending.response);
  const card = await screen.findByText("合成作品");
  expect(read).not.toHaveBeenCalled();
  fireEvent.click(card);
  await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
  expect(JSON.parse(write.mock.calls[0][0]).action).toEqual({
    kind: "automatic",
  });
  focus();
  state.added = true;
  await pending.send(
    json({ snapshot: snapshot(), applied: "committed", prompts: [] }),
  );
  await waitFor(() => expect(screen.queryByText(heading())).toBeNull());
  expect(screen.getAllByText("海边")).toHaveLength(1);
  await enter();
  for (let i = 0; i < 2; i++) {
    const panel = await open();
    await within(panel).findByText("海边");
    expect(within(panel).queryByText(heading())).toBeNull();
    back();
    expect(panel.isConnected).toBe(false);
    expect(
      document.querySelector('.viewer .canvas img[alt="第 1 页"]'),
    ).toBeTruthy();
  }
  expect(write).toHaveBeenCalledTimes(1);
});

it("返回先关子菜单再关阅读面板，关后提交失败重开仍可原号重试", async () => {
  const { write } = start();
  await screen.findByText(heading());
  await enter();
  const panel = await open();
  await expand(1, panel);
  fireEvent.click(within(panel).getByLabelText("更多操作 海边"));
  await within(panel).findByText(/seaside/);
  back();
  expect(panel.isConnected).toBe(true);
  expect(within(panel).queryByText(/seaside/)).toBeNull();
  const pending = delayed();
  write.mockReturnValueOnce(pending.response);
  fireEvent.click(within(panel).getByText("海边"));
  await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
  back();
  expect(panel.isConnected).toBe(false);
  await pending.send(json({}, 503));
  const reopened = await open();
  fireEvent.click(await within(reopened).findByText("重试保存"));
  await waitFor(() => expect(write).toHaveBeenCalledTimes(2));
  expect(write.mock.calls[1]).toEqual(write.mock.calls[0]);
  await waitFor(() =>
    expect(within(reopened).queryByText(heading())).toBeNull(),
  );
  await within(reopened).findByText("海边");
  back();
  back();
  await screen.findByText("开始阅读");
  await screen.findByText("海边");
  expect(screen.queryByText(heading())).toBeNull();
  expect(write).toHaveBeenCalledTimes(2);
});

it("管理员添加后降权，原请求迟到失败不可让访客重放", async () => {
  const { write, selection, resume } = start();
  await expand();
  const pending = delayed();
  write.mockReturnValueOnce(pending.response);
  fireEvent.click(screen.getByText("海边"));
  await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
  fireEvent(window, new Event("pagehide"));
  await screen.findByText(/正在确认资料库访问权限/);
  expect(screen.queryByText(heading())).toBeNull();
  selection.libraries[0].role = "reader";
  resume(selection.libraries[0]);
  fireEvent(window, new Event("pageshow"));
  await expand(2);
  await pending.send(json({}, 503));
  expect(screen.getAllByText("待确认标签")).toHaveLength(2);
  expect(screen.queryByText(/海边|重试保存/)).toBeNull();
  expect(write).toHaveBeenCalledTimes(1);
});

it("阅读器面板关闭前的读取迟到，不再自动采纳或覆盖重开结果", async () => {
  const { state, read, snapshot, write } = start();
  state.automatic = true;
  await screen.findByText(heading());
  expect(write).not.toHaveBeenCalled();
  await enter();
  const prior = read.mock.calls.length;
  const pending = delayed();
  state.automatic = true;
  const old = json(snapshot());
  read.mockReturnValueOnce(pending.response);
  const panel = await open();
  await waitFor(() => expect(read).toHaveBeenCalledTimes(prior + 1));
  back();
  expect(panel.isConnected).toBe(false);
  state.automatic = false;
  state.name = "河畔";
  const current = await open();
  await expand(1, current);
  await pending.send(old);
  expect(within(current).getByText("河畔")).toBeTruthy();
  expect(screen.queryByText("海边")).toBeNull();
  expect(write).not.toHaveBeenCalled();
});

it("提交途中服务撤回阅读标签能力，恢复后丢弃旧失败和重试意图", async () => {
  const { session, state, write } = start();
  await expand();
  const pending = delayed();
  write.mockReturnValueOnce(pending.response);
  fireEvent.click(screen.getByText("海边"));
  await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
  session.capabilities = ["integerRatings", "multiLibrary"];
  focus();
  await screen.findByLabelText("采纳 旧建议");
  expect(screen.queryByText(heading())).toBeNull();
  state.name = "河畔";
  session.capabilities.push("readingTags");
  focus();
  await expand();
  await pending.send(json({}, 503));
  expect(screen.getByText("河畔")).toBeTruthy();
  expect(screen.queryByText(/海边|重试保存|旧建议/)).toBeNull();
  expect(write).toHaveBeenCalledTimes(1);
});
