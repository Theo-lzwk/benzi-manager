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
  EVENTS,
  coverUrl,
  type IpcError,
  type SuggestionsListArgs,
  type SuggestionsPage,
  type SuggestionsSummaryDto,
} from "../../ipc";
import { emitMockEvent } from "../../ipc/mockEvents";
import { createLibraryMock } from "../../mocks/libraryMock";

let lifetime: AbortController;

beforeEach(() => {
  lifetime = new AbortController();
});

afterEach(() => {
  cleanup();
  lifetime.abort();
  clearMocks();
  localStorage.clear();
});

function mount(
  count = 3,
  handler?: (
    mock: ReturnType<typeof createLibraryMock>,
  ) => ReturnType<typeof createLibraryMock>,
) {
  const mock = createLibraryMock(count, lifetime.signal);
  const invoke = vi.fn(handler?.(mock) ?? mock);
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  return invoke;
}

const title = (id: number) => "サンプル作品 " + String(id).padStart(5, "0");
const group = (id: number) => screen.getByRole("article", { name: title(id) });

async function openSuggestions() {
  fireEvent.click(screen.getByRole("button", { name: /^待确认/u }));
  await screen.findByRole("heading", { name: "待确认" });
}

test("侧栏显示初始建议数，并在建议变更和作品移除时重新读取总数", async () => {
  let total = 4;
  mount(3, (mock) => (name, payload) => {
    if (name === "suggestions_summary") {
      return {
        total,
        works: 0,
        byNamespace: [],
      } satisfies SuggestionsSummaryDto;
    }
    return mock(name, payload);
  });
  const nav = within(screen.getByRole("navigation", { name: "主导航" }));
  const pending = await nav.findByRole("button", { name: "待确认 4" });
  expect(pending.parentElement?.previousElementSibling).toBe(
    nav.getByRole("button", { name: "Tag" }),
  );
  expect(pending.nextElementSibling).toBe(
    nav.getByRole("button", { name: "Tag 设置" }),
  );
  total = 8;
  await act(() => emitMockEvent(EVENTS.suggestionsChanged, { total }));
  expect(await nav.findByRole("button", { name: "待确认 8" })).toBe(pending);
  total = 0;
  await act(() =>
    emitMockEvent(EVENTS.libraryChanged, {
      added: [],
      updated: [],
      removed: [1, 2, 3],
      reset: false,
    }),
  );
  expect(await nav.findByRole("button", { name: "待确认" })).toBe(pending);
});

test("全部接受使用筛选前的总数，确认后发送无筛选接受命令", async () => {
  const invoke = mount();
  await openSuggestions();
  fireEvent.change(screen.getByRole("combobox", { name: "命名空间" }), {
    target: { value: "content" },
  });
  fireEvent.click(screen.getByRole("checkbox", { name: "只看高置信度" }));
  const all = await screen.findByRole("button", { name: "全部接受（4 条）" });
  expect(all.classList.contains("primary")).toBe(true);
  fireEvent.click(all);
  const dialog = screen.getByRole("dialog", { name: "接受全部建议" });
  expect(within(dialog).getByText("接受全部 4 条建议？")).toBeTruthy();
  expect(
    invoke.mock.calls.some(([name]) => name === "suggestions_accept_where"),
  ).toBe(false);
  fireEvent.click(within(dialog).getByRole("button", { name: "接受全部" }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("suggestions_accept_where", {
      args: { namespace: null, highOnly: false },
    }),
  );
  expect(
    await screen.findByRole("button", { name: "全部接受（0 条）" }),
  ).toHaveProperty("disabled", true);
});

test("命名空间和置信度筛选使用正确参数、数量和样式", async () => {
  const invoke = mount();
  await openSuggestions();
  await screen.findByRole("option", { name: "内容（2）" });
  const low = await screen.findByText("内容：示例主题");
  expect(low.closest("li")?.dataset.lowConfidence).toBe("true");
  fireEvent.change(screen.getByRole("combobox", { name: "命名空间" }), {
    target: { value: "content" },
  });
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("suggestions_list", {
      args: { namespace: "content", highOnly: false, cursor: null, limit: 50 },
    }),
  );
  fireEvent.click(screen.getByRole("checkbox", { name: "只看高置信度" }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("suggestions_list", {
      args: { namespace: "content", highOnly: true, cursor: null, limit: 50 },
    }),
  );
  await screen.findByRole("option", { name: "内容（1）" });
  await screen.findByRole("article", { name: title(3) });
  expect(screen.queryByText("内容：示例主题")).toBeNull();
});

test("逐条接受和拒绝，清空的作品组移除", async () => {
  const invoke = mount();
  await openSuggestions();
  fireEvent.click(
    await screen.findByRole("button", { name: "接受建议 测试署名" }),
  );
  await waitFor(() =>
    expect(screen.queryByRole("article", { name: title(1) })).toBeNull(),
  );
  expect(invoke).toHaveBeenCalledWith("suggestions_accept", {
    args: { ids: [1] },
  });
  fireEvent.click(
    within(group(2)).getByRole("button", { name: "拒绝建议 示例主题" }),
  );
  await waitFor(() =>
    expect(
      screen.queryByRole("button", { name: "拒绝建议 示例主题" }),
    ).toBeNull(),
  );
  expect(invoke).toHaveBeenCalledWith("suggestions_reject", {
    args: { ids: [3] },
  });
  expect(within(group(2)).getByText("语言：示例语言")).toBeTruthy();
  await screen.findByRole("button", { name: "待确认 2" });
});

test.each([
  ["全部接受", "suggestions_accept"],
  ["全部拒绝", "suggestions_reject"],
])("作品组的%s提交组内所有 ID", async (label, command) => {
  const invoke = mount();
  await openSuggestions();
  const work = await screen.findByRole("article", { name: title(2) });
  fireEvent.click(within(work).getByRole("button", { name: label }));
  await waitFor(() =>
    expect(screen.queryByRole("article", { name: title(2) })).toBeNull(),
  );
  expect(invoke).toHaveBeenCalledWith(command, { args: { ids: [2, 3] } });
  expect(group(3)).toBeTruthy();
});

test("筛选批量接受先确认条数，取消不提交，确认提交整个筛选", async () => {
  const invoke = mount();
  await openSuggestions();
  await screen.findByRole("option", { name: "内容（2）" });
  fireEvent.change(screen.getByRole("combobox", { name: "命名空间" }), {
    target: { value: "content" },
  });
  await screen.findByRole("article", { name: title(3) });
  const bulk = screen.getByRole("button", { name: "接受当前筛选下的全部" });
  fireEvent.click(bulk);
  let dialog = within(screen.getByRole("dialog"));
  expect(dialog.getByText("将接受 2 条 Tag 建议。继续吗？")).toBeTruthy();
  fireEvent.click(dialog.getByRole("button", { name: "取消" }));
  expect(
    invoke.mock.calls.some(([name]) => name === "suggestions_accept_where"),
  ).toBe(false);
  fireEvent.click(bulk);
  dialog = within(screen.getByRole("dialog"));
  fireEvent.click(dialog.getByRole("button", { name: "接受全部" }));
  await screen.findByText("没有待确认的 Tag");
  expect(invoke).toHaveBeenCalledWith("suggestions_accept_where", {
    args: { namespace: "content", highOnly: false },
  });
  await screen.findByRole("button", { name: "待确认 2" });
});

test("滚动加载下一页，保留上一页的作品", async () => {
  const invoke = mount(
    3,
    (mock) => (name, payload) =>
      name === "suggestions_list" && payload && "args" in payload
        ? mock(name, {
            args: { ...(payload.args as SuggestionsListArgs), limit: 2 },
          })
        : mock(name, payload),
  );
  await openSuggestions();
  await screen.findByRole("article", { name: title(2) });
  expect(screen.queryByRole("article", { name: title(1) })).toBeNull();
  fireEvent.scroll(screen.getByRole("region", { name: "待确认的 Tag" }));
  await screen.findByRole("article", { name: title(1) });
  expect(invoke).toHaveBeenCalledWith("suggestions_list", {
    args: { namespace: null, highOnly: false, cursor: 2, limit: 50 },
  });
  expect(group(2)).toBeTruthy();
});

test("没有待确认项时显示空状态", async () => {
  mount(0);
  await openSuggestions();
  await screen.findByText("没有待确认的 Tag");
  expect(
    screen.getByRole<HTMLButtonElement>("button", {
      name: "接受当前筛选下的全部",
    }).disabled,
  ).toBe(true);
});

test("处理失败使用错误提示并保留原条目", async () => {
  mount(3, (mock) => (name, payload) => {
    if (name === "suggestions_reject") {
      throw {
        code: "busy",
        message: "暂时无法处理建议",
        detail: null,
        retryable: true,
      } satisfies IpcError;
    }
    return mock(name, payload);
  });
  await openSuggestions();
  const reject = await screen.findByRole<HTMLButtonElement>("button", {
    name: "拒绝建议 测试署名",
  });
  fireEvent.click(reject);
  await screen.findByText("暂时无法处理建议");
  expect(reject.disabled).toBe(false);
  expect(within(group(1)).getByText("作者：测试署名")).toBeTruthy();
});

test.each([
  ["全部接受", "suggestions_accept"],
  ["全部拒绝", "suggestions_reject"],
])("%s返回部分条数时提示并重新读取列表", async (label, command) => {
  let expiry = false;
  const invoke = mount(3, (mock) => (name, payload) => {
    if (name === command) {
      expiry = true;
      return mock(name, { args: { ids: [2] } });
    }
    if (name === "suggestions_list" && expiry) {
      const page = mock(name, payload) as SuggestionsPage;
      return {
        ...page,
        works: page.works.map((work) =>
          work.workId === 2
            ? {
                ...work,
                items: work.items.map((item) => ({
                  ...item,
                  id: 99,
                  name: "重新生成的示例主题",
                })),
              }
            : work,
        ),
      };
    }
    return mock(name, payload);
  });
  await openSuggestions();
  const work = await screen.findByRole("article", { name: title(2) });
  fireEvent.click(within(work).getByRole("button", { name: label }));
  await screen.findByText("部分建议已更新，列表已刷新");
  await screen.findByText("内容：重新生成的示例主题");
  expect(
    invoke.mock.calls.filter(([name]) => name === "suggestions_list").length,
  ).toBeGreaterThan(1);
});

test("单条建议过期且没有变更事件时也会刷新列表", async () => {
  let regenerated = false;
  mount(3, (mock) => (name, payload) => {
    if (name === "suggestions_reject") {
      regenerated = true;
      return 0;
    }
    if (name === "suggestions_list" && regenerated) {
      const page = mock(name, payload) as SuggestionsPage;
      return {
        ...page,
        works: page.works.filter((work) => work.workId !== 1),
      };
    }
    return mock(name, payload);
  });
  await openSuggestions();
  fireEvent.click(
    await screen.findByRole("button", { name: "拒绝建议 测试署名" }),
  );
  await screen.findByText("部分建议已更新，列表已刷新");
  await waitFor(() =>
    expect(screen.queryByRole("article", { name: title(1) })).toBeNull(),
  );
});

test("封面和标题能打开详情，接受后建议进入标签区并隐藏空建议行", async () => {
  const invoke = mount();
  await openSuggestions();
  const cover = await screen.findByRole("button", {
    name: "打开" + title(1) + "的详情",
  });
  expect(cover.querySelector("img")?.getAttribute("src")).toBe(
    coverUrl(1, "1"),
  );
  fireEvent.click(cover);
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  const drawer = within(
    await screen.findByRole("region", { name: "作品详情" }),
  );
  const accept = await drawer.findByRole("button", {
    name: "接受建议 测试署名",
  });
  const pending = drawer
    .getByRole("heading", { name: "待选" })
    .closest(".tag-group");
  expect(pending).toBe(accept.closest(".detail-tags")?.lastElementChild);
  expect(pending?.contains(accept)).toBe(true);
  expect(drawer.getAllByText(/测试署名/)).toHaveLength(1);
  expect(
    drawer.queryByRole("button", { name: "筛选 Tag 测试署名" }),
  ).toBeNull();
  fireEvent.click(drawer.getByRole("button", { name: "接受建议 测试署名" }));
  await drawer.findByRole("button", { name: "筛选 Tag 测试署名" });
  expect(drawer.queryByText("待选")).toBeNull();
  await waitFor(() =>
    expect(
      drawer.queryByRole("button", { name: "接受建议 测试署名" }),
    ).toBeNull(),
  );
  expect(invoke).toHaveBeenCalledWith("suggestions_for_work", {
    args: { workId: 1 },
  });
  fireEvent.click(drawer.getByRole("button", { name: "返回" }));

  fireEvent.click(await screen.findByRole("button", { name: title(2) }));
  fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  expect(
    await within(
      await screen.findByRole("region", { name: "作品详情" }),
    ).findByRole("button", {
      name: "拒绝建议 示例主题",
    }),
  ).toBeTruthy();
});

test("设置页调用重新识别，后台状态随 jobs:summary 变化", async () => {
  const invoke = mount();
  fireEvent.click(screen.getByRole("button", { name: "设置" }));
  const rebuild = await screen.findByRole("button", {
    name: "重新识别 Tag",
    description: "按内置词典重新识别全部作品的 Tag 建议，已拒绝的不会再出现",
  });
  fireEvent.click(rebuild);
  expect(invoke).toHaveBeenCalledWith("suggestions_rebuild", {});
  await screen.findByText("已开始重新识别");
  await screen.findByText("后台任务 1 项");
  await waitFor(() =>
    expect(screen.getByRole("region", { name: "后台状态" }).dataset.state).toBe(
      "idle",
    ),
  );
});

test.each([
  ["Enter", "suggestions_accept"],
  ["Delete", "suggestions_reject"],
])("Tab 可聚焦建议，%s 在建议上提交对应命令", async (key, command) => {
  const invoke = mount();
  await openSuggestions();
  const tag = await screen.findByRole<HTMLButtonElement>("button", {
    name: "接受建议 测试署名",
  });
  expect(tag.tabIndex).toBe(0);
  tag.focus();
  expect(document.activeElement).toBe(tag);
  fireEvent.keyDown(tag, { key });
  await waitFor(() =>
    expect(screen.queryByRole("article", { name: title(1) })).toBeNull(),
  );
  expect(invoke).toHaveBeenCalledWith(command, { args: { ids: [1] } });
});
