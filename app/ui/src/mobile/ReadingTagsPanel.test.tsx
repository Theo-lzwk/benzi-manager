import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, expect, it, vi } from "vitest";
import {
  createApi,
  type Detail,
  type MobileReadingSnapshot as Snapshot,
} from "./api";
import { ReadingTagsPanel } from "./ReadingTagsPanel";
import { ReadingTagsServer } from "./readingTags";
import { Context, defaults } from "./shared";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  localStorage.clear();
});
const work: Detail = {
  workId: 7,
  title: "合成作品",
  kind: "comic",
  tags: [],
  rating: null,
  series: [],
  notes: null,
  notesUpdatedAt: null,
  ratingSource: null,
  acquiredAt: null,
  editions: [],
  suggestions: [{ id: 17, namespace: "content", name: "旧待选" }],
};
function snapshot(): Snapshot {
  return {
    workId: 7,
    libraryUid: "a",
    selectionEpoch: "1",
    dataGeneration: "1",
    mode: "learning",
    status: "ready",
    issues: [],
    revision: "rev1",
    remaining: 2,
    counts: { content: 2 },
    formal: [],
    suggestions: [],
    canAutomatic: false,
    candidates: ["旅行", "登山"].map((name, i) => ({
      id: "c" + i,
      namespace: "content",
      name,
      targetId: i + 1,
      rawTags: i ? ["climbing"] : ["travel", "trip"],
      pendingIds: i ? [] : [17],
      state: "manual",
      reason: "",
      singleOnly: false,
      actions: ["add", "addAndFavorite", "ignore", "block"],
    })),
  };
}
function done(): Snapshot {
  const view = snapshot();
  return {
    ...view,
    candidates: [],
    revision: "rev2",
    counts: {},
    remaining: 0,
    formal: view.candidates.map((item, i) => ({
      id: i + 1,
      namespace: "content",
      name: item.name,
      source: "manual",
      confirmed: true,
    })),
  };
}
const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status });
async function setup(view = snapshot()) {
  const server = {
    serverId: "test",
    sessionId: 1,
    role: "admin",
    capabilities: ["multiLibrary", "readingTags", "tagRemoval"],
  };
  const fetcher = vi
    .fn<typeof fetch>()
    .mockResolvedValueOnce(json(server))
    .mockResolvedValueOnce(
      json({
        libraryUid: view.libraryUid,
        selectionEpoch: "1",
        libraries: [
          {
            libraryUid: view.libraryUid,
            dataGeneration: "1",
            name: "测试",
            icon: "book",
            role: "admin",
            unavailable: false,
            workCount: "1",
          },
        ],
      }),
    );
  vi.stubGlobal("fetch", fetcher);
  const auth = createApi(vi.fn());
  const me = await auth.me();
  const api = auth.bind(me, await auth.libraries());
  fetcher.mockClear();
  fetcher.mockResolvedValueOnce(json(view));
  function mount(id = "test", userId = 1) {
    return render(
      <StrictMode>
        <Context.Provider
          value={{
            api,
            settings: defaults,
            clean: false,
            open: vi.fn(),
            update: vi.fn(),
            identity: { role: "admin", userId },
          }}
        >
          <ReadingTagsServer.Provider value={id}>
            <ReadingTagsPanel work={work} />
          </ReadingTagsServer.Provider>
        </Context.Provider>
      </StrictMode>,
    );
  }
  return {
    fetcher,
    mount,
    body: (index: number) =>
      JSON.parse(String(fetcher.mock.calls[index][1]?.body)),
  };
}
const heading = "作品自带标签（2）";
const click = (s: string) => fireEvent.click(screen.getByText(s));
async function expand() {
  fireEvent.click(await screen.findByText(heading));
}
it("手势滚动取消长按，长按显示全部原词并吞掉合成点击，屏蔽需确认", async () => {
  const { mount, fetcher, body } = await setup();
  mount();
  await expand();
  const chip = screen.getByText("旅行");
  expect(screen.queryByText("旧待选")).toBeNull();
  vi.useFakeTimers();
  fireEvent.pointerDown(chip, {
    clientX: 5,
    clientY: 5,
    button: 0,
    isPrimary: true,
  });
  fireEvent.pointerMove(chip, { clientX: 5, clientY: 95 });
  act(() => vi.advanceTimersByTime(600));
  fireEvent.pointerUp(chip);
  fireEvent.click(chip, { detail: 1 });
  expect(screen.queryByRole("dialog")).toBeNull();
  fireEvent.pointerDown(chip, {
    clientX: 5,
    clientY: 5,
    button: 0,
    isPrimary: true,
  });
  act(() => vi.advanceTimersByTime(600));
  fireEvent.pointerUp(chip);
  fireEvent.click(chip, { detail: 1 });
  vi.useRealTimers();
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.getByText("原词 · travel")).toBeTruthy();
  expect(dialog.getByText("原词 · trip")).toBeTruthy();
  expect(dialog.getByText("已合并旧待选")).toBeTruthy();
  for (const [label, icon] of [
    ["添加到本作", "plus"],
    ["设为常用", "star"],
    ["忽略", "eyeOff"],
    ["屏蔽", "block"],
  ]) {
    expect(
      dialog.getByText(label).querySelector('[data-icon="' + icon + '"]'),
    ).toBeTruthy();
  }
  expect(dialog.getByText("本库 · 同时添加到本作")).toBeTruthy();
  click("屏蔽");
  expect(dialog.getByText(/保留已添加/)).toBeTruthy();
  expect(fetcher).toHaveBeenCalledTimes(1);
  const view = snapshot();
  view.candidates.shift();
  fetcher.mockResolvedValueOnce(
    json({
      snapshot: {
        ...view,
        remaining: 1,
        counts: { content: 1 },
        revision: "next",
      },
      applied: "committed",
      prompts: [],
    }),
  );
  click("确认屏蔽");
  await screen.findByText("作品自带标签（1）");
  expect(body(1).action).toEqual({
    kind: "select",
    ids: ["c0"],
    action: "block",
  });
  expect(screen.queryByText("旅行")).toBeNull();
});
it("长按松手合成点击落在菜单第一项不提交，紧接着主动点一次只添加一次", async () => {
  const { mount, fetcher, body } = await setup();
  mount();
  await expand();
  const chip = screen.getByText("旅行");
  vi.useFakeTimers();
  fireEvent.pointerDown(chip, {
    pointerType: "touch",
    button: 0,
    isPrimary: true,
  });
  act(() => vi.advanceTimersByTime(500));
  const first = screen.getByText("添加到本作");
  fireEvent.pointerUp(chip, { pointerType: "touch" });
  fireEvent.click(first, { detail: 1 });
  expect(screen.getByRole("dialog")).toBeTruthy();
  expect(fetcher).toHaveBeenCalledTimes(1);
  vi.useRealTimers();
  fetcher.mockResolvedValueOnce(
    json({ snapshot: done(), applied: "committed", prompts: [] }),
  );
  fireEvent.pointerDown(first, finger);
  fireEvent.pointerUp(first, finger);
  fireEvent.click(first, { detail: 1 });
  await screen.findByText("已添加到本作");
  expect(fetcher).toHaveBeenCalledTimes(2);
  expect(body(1).action).toEqual({
    kind: "select",
    action: "add",
    ids: ["c0"],
  });
});

const finger = {
  pointerId: 1,
  pointerType: "touch",
  button: 0,
  isPrimary: true,
};
function release(target: Element, clicked = target) {
  fireEvent.pointerUp(target, finger);
  fireEvent.click(clicked, { detail: 1 });
}
it("长按后异位合成点击不写，返回后对原标签的无指针激活仍生效", async () => {
  const { mount, fetcher } = await setup();
  mount();
  await expand();
  const chip = screen.getByText("旅行");
  vi.useFakeTimers();
  fireEvent.pointerDown(chip, finger);
  act(() => vi.advanceTimersByTime(600));
  release(chip, screen.getByText("添加到本作"));
  fireEvent.keyDown(screen.getByText("设为常用"), { key: "Escape" });
  expect(fetcher).toHaveBeenCalledTimes(1);
  vi.useRealTimers();
  fetcher.mockResolvedValueOnce(
    json({ snapshot: done(), applied: "committed", prompts: [] }),
  );
  fireEvent.click(chip, { detail: 0 });
  await screen.findByText("已添加到本作");
  expect(fetcher).toHaveBeenCalledTimes(2);
});
it("按住保存中的旧候选，回执重排后松到新候选不再提交", async () => {
  const { mount, fetcher } = await setup();
  mount();
  await expand();
  let resolve!: (value: Response) => void;
  fetcher.mockReturnValueOnce(
    new Promise<Response>((done) => {
      resolve = done;
    }),
  );
  const first = screen.getByText("旅行");
  click("旅行");
  expect(first.hasAttribute("disabled")).toBe(true);
  vi.useFakeTimers();
  fireEvent.pointerDown(first, finger);
  act(() => vi.advanceTimersByTime(600));
  expect(screen.queryByRole("dialog")).toBeNull();
  vi.useRealTimers();
  const view = snapshot();
  view.candidates.shift();
  await act(async () =>
    resolve(
      json({
        snapshot: {
          ...view,
          remaining: 1,
          counts: { content: 1 },
          revision: "next",
        },
        applied: "committed",
        prompts: [],
      }),
    ),
  );
  expect(first.isConnected).toBe(false);
  release(screen.getByText("登山"));
  expect(fetcher).toHaveBeenCalledTimes(2);
});

it.each(["返回", "改位", "确认返回"])(
  "按住菜单时%s，不能触发底层或相邻动作",
  async (mode) => {
    const { mount, fetcher } = await setup();
    mount();
    await expand();
    fireEvent.click(screen.getByLabelText("更多操作 旅行"));
    if (mode === "确认返回") click("屏蔽");
    const held = screen.getByText(
      mode === "确认返回" ? "确认屏蔽" : "设为常用",
    );
    fireEvent.pointerDown(held, finger);
    if (mode !== "改位") fireEvent.keyDown(held, { key: "Escape" });
    const next = screen.getByText(mode === "返回" ? "旅行" : "忽略");
    release(mode === "改位" ? held : next, next);
    expect(fetcher).toHaveBeenCalledTimes(1);
    expect(screen.getByText(heading)).toBeTruthy();
  },
);

it("同按钮跨 SVG 子节点可点击，跨旧待选、正式移除或取消的手势不能写", async () => {
  const view = done();
  view.suggestions = work.suggestions!;
  const { mount, fetcher } = await setup(view);
  mount();
  const accept = await screen.findByLabelText("采纳 旧待选");
  const ignore = screen.getByLabelText("忽略 旧待选");
  const remove = screen.getByLabelText("移除 Tag 旅行");
  fireEvent.pointerDown(accept, finger);
  release(accept, ignore);
  fireEvent.pointerDown(ignore, finger);
  release(remove);
  fireEvent.pointerDown(remove, finger);
  fireEvent.pointerCancel(remove, finger);
  fireEvent.click(remove, { detail: 1 });
  expect(fetcher).toHaveBeenCalledTimes(1);
  fetcher
    .mockResolvedValueOnce(new Response(null, { status: 204 }))
    .mockResolvedValueOnce(json(done()));
  fireEvent.pointerDown(accept.querySelector("path")!, finger);
  release(accept.querySelector("svg")!, accept);
  await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(3));
  expect(fetcher.mock.calls[1][0]).toBe("/api/v1/works/7/tags/17/accept");
});

it("按住批量选择中的候选再退回单项，松手不可添加，键盘与辅助点击仍可操作", async () => {
  const { mount, fetcher } = await setup();
  mount();
  await expand();
  fireEvent.click(screen.getByLabelText("批量选择"));
  const chip = screen.getByText("旅行");
  fireEvent.pointerDown(chip, finger);
  fireEvent.keyDown(chip, { key: "Escape" });
  release(screen.getByText("旅行"));
  expect(fetcher).toHaveBeenCalledTimes(1);
  fetcher.mockResolvedValueOnce(
    json({ snapshot: done(), applied: "committed", prompts: [] }),
  );
  fireEvent.click(screen.getByText("登山"), { detail: 0 });
  await screen.findByText("已添加到本作");
  expect(fetcher).toHaveBeenCalledTimes(2);
});

it("按住期间曾禁用，即使恢复同一按钮也不能写；已卸载菜单不能点穿到标签区外", async () => {
  const { mount, fetcher } = await setup();
  mount();
  await expand();
  const chip = screen.getByText("旅行");
  fireEvent.pointerDown(chip, finger);
  chip.setAttribute("disabled", "");
  chip.removeAttribute("disabled");
  release(chip);
  expect(fetcher).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByLabelText("更多操作 旅行"));
  const action = screen.getByText("设为常用");
  fireEvent.pointerDown(action, finger);
  fireEvent.keyDown(action, { key: "Escape" });
  const outside = vi.fn();
  render(<button onClick={outside}>其他控件</button>);
  const other = screen.getByText("其他控件");
  release(other);
  expect(outside).not.toHaveBeenCalled();
  fireEvent.pointerDown(other, finger);
  release(other);
  expect(outside).toHaveBeenCalledTimes(1);
  expect(fetcher).toHaveBeenCalledTimes(1);
});

it("批量确认显示本作范围，回执清零隐藏，一次只答一个学习提示且使用原号", async () => {
  const { mount, fetcher, body } = await setup();
  mount();
  await expand();
  fireEvent.click(screen.getByLabelText("批量选择"));
  click("旅行");
  click("登山");
  click("添加到本作（2）");
  expect(screen.getByText("仅添加到本作。")).toBeTruthy();
  expect(fetcher).toHaveBeenCalledTimes(1);
  fetcher
    .mockResolvedValueOnce(
      json({ snapshot: done(), applied: "committed", prompts: [1, 2] }),
    )
    .mockResolvedValueOnce(
      json({
        snapshot: { ...done(), revision: "rev3" },
        applied: "committed",
        prompts: [],
      }),
    );
  click("确认添加");
  await screen.findByText("稍后");
  expect(screen.getAllByText("稍后")).toHaveLength(1);
  expect(body(1).action).toEqual({
    kind: "select",
    ids: ["c0", "c1"],
    action: "add",
  });
  expect(screen.queryByText(/作品自带标签/)).toBeNull();
  expect(screen.getByLabelText("移除 Tag 旅行")).toBeTruthy();
  click("稍后");
  await screen.findByText("已推迟提示");
  expect(body(2)).toMatchObject({
    revision: "rev2",
    action: {
      kind: "respond",
      original: body(1).operationId,
      tag: 1,
      answer: "later",
    },
  });
  expect(screen.queryByText("稍后")).toBeNull();
});
it("待明确项提示在桌面指定对照，单选项不可批量，已失效的提交不重放", async () => {
  const view = snapshot();
  view.candidates[0].state = "clarify";
  view.candidates[1].singleOnly = true;
  const { mount, fetcher } = await setup(view);
  mount();
  await expand();
  click("旅行");
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.queryByText("添加到本作")).toBeNull();
  expect(dialog.queryByText("设为常用")).toBeNull();
  expect(dialog.getByText(/桌面 Tag 管理中设置原词对照/)).toBeTruthy();
  fireEvent.click(dialog.getByLabelText("返回标签"));
  fireEvent.click(screen.getByLabelText("批量选择"));
  expect(screen.getByText("登山").hasAttribute("disabled")).toBe(true);
  click("旅行");
  expect(screen.getByText("添加到本作（1）").hasAttribute("disabled")).toBe(
    true,
  );
  fireEvent.click(screen.getByLabelText("取消选择"));
  fetcher
    .mockResolvedValueOnce(json({ error: { code: "conflict" } }, 409))
    .mockResolvedValueOnce(json({ ...view, canAutomatic: true }));
  click("登山");
  await screen.findByText("重新读取");
  expect(screen.queryByText("重试保存")).toBeNull();
  click("重新读取");
  await screen.findByText(heading);
  expect(fetcher).toHaveBeenCalledTimes(3);
});
it("正式移除与旧建议接受沿用原入口，刷新快照不会再次自动", async () => {
  const view = snapshot();
  view.suggestions = [{ ...work.suggestions![0], source: "local" }];
  const { mount, fetcher } = await setup(view);
  mount();
  const accepted = {
    ...view,
    suggestions: [],
    formal: [
      { ...work.suggestions![0], id: 42, confirmed: true, source: "manual" },
    ],
    canAutomatic: true,
  };
  fetcher
    .mockResolvedValueOnce(new Response(null, { status: 204 }))
    .mockResolvedValueOnce(json(accepted))
    .mockResolvedValueOnce(new Response(null, { status: 204 }))
    .mockResolvedValueOnce(json({ ...accepted, formal: [] }));
  expect((await screen.findByText("旧待选")).title).toBe("待选 · 本地元数据");
  expect(screen.getByLabelText("忽略 旧待选")).toBeTruthy();
  fireEvent.click(screen.getByLabelText("采纳 旧待选"));
  fireEvent.click(await screen.findByLabelText("移除 Tag 旧待选"));
  await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(5));
  await screen.findByText(heading);
  expect(screen.queryByText("旧待选")).toBeNull();
  expect(fetcher.mock.calls.map(([path]) => path)).toEqual(
    [
      "reading-tags",
      "tags/17/accept",
      "reading-tags",
      "tags/42",
      "reading-tags",
    ].map((s) => "/api/v1/works/7/" + s),
  );
});
it("展开偏好按服务、身份、库和模式隔离，关闭重入保留当前选择", async () => {
  const { mount, fetcher } = await setup();
  const initial = mount();
  await expand();
  initial.unmount();
  for (const [server, user, mode, expanded] of [
    ["test", 1, "learning", true],
    ["other", 1, "learning", false],
    ["test", 2, "learning", false],
    ["test", 1, "curated", false],
  ] as const) {
    fetcher.mockResolvedValueOnce(json({ ...snapshot(), mode }));
    const current = mount(server, user);
    expect(
      (await screen.findByText(heading)).getAttribute("aria-expanded"),
    ).toBe(String(expanded));
    current.unmount();
  }
  const other = await setup({ ...snapshot(), libraryUid: "b" });
  other.mount();
  expect((await screen.findByText(heading)).getAttribute("aria-expanded")).toBe(
    "false",
  );
});
it("键盘和外点逐层返回，常用优先及批量选择不提前写入", async () => {
  const { mount, fetcher } = await setup({ ...snapshot(), mode: "curated" });
  mount();
  await expand();
  expect(screen.getByText(/常用优先/)).toBeTruthy();
  const chip = screen.getByText("旅行");
  fireEvent.keyDown(chip, { key: "F10", shiftKey: true });
  const dialog = screen.getByRole("dialog", { name: "标签操作" });
  click("屏蔽");
  fireEvent.keyDown(screen.getByText("确认屏蔽"), { key: "Escape" });
  expect(screen.getByText("原词 · trip")).toBeTruthy();
  fireEvent.pointerDown(dialog);
  fireEvent.click(dialog);
  expect(screen.queryByRole("dialog")).toBeNull();
  const batch = screen.getByLabelText("批量选择");
  expect(batch.querySelector('[data-icon="multiSelect"]')).toBeTruthy();
  fireEvent.click(batch);
  click("旅行");
  expect(chip.getAttribute("aria-pressed")).toBe("true");
  expect(screen.getByText(/本作已选 1 项/)).toBeTruthy();
  fireEvent.keyDown(chip, { key: "Escape" });
  expect(screen.getByLabelText("批量选择")).toBeTruthy();
  expect(fetcher).toHaveBeenCalledTimes(1);
});

it("最后一项成功后正式计数和短提示同步，提示消失不影响正式标签", async () => {
  const view = snapshot();
  view.candidates.pop();
  view.remaining = view.counts.content = 1;
  const { mount, fetcher } = await setup(view);
  mount();
  fireEvent.click(await screen.findByText("作品自带标签（1）"));
  const next = done();
  next.formal.pop();
  fetcher.mockResolvedValueOnce(
    json({ snapshot: next, applied: "committed", prompts: [] }),
  );
  vi.useFakeTimers();
  await act(async () => {
    click("旅行");
  });
  expect(screen.getByText("正式标签（1）")).toBeTruthy();
  expect(screen.queryByText(/作品自带标签/)).toBeNull();
  expect(screen.getByRole("status").textContent).toBe("已添加到本作");
  act(() => vi.advanceTimersByTime(3000));
  expect(screen.queryByText("已添加到本作")).toBeNull();
  expect(screen.getByText("旅行")).toBeTruthy();
});

it("断线重开修订不同只能重读，不能重用原请求或自动再写", async () => {
  const { mount, fetcher } = await setup();
  const page = mount();
  await expand();
  fetcher.mockRejectedValueOnce(new TypeError("断线"));
  click("旅行");
  await screen.findByText("重试保存");
  page.unmount();
  const fresh = { ...snapshot(), canAutomatic: true, revision: "changed" };
  fetcher.mockResolvedValueOnce(json(fresh)).mockResolvedValueOnce(json(fresh));
  mount();
  await screen.findByText("重新读取");
  expect(screen.queryByText("重试保存")).toBeNull();
  click("重新读取");
  await screen.findByText(heading);
  expect(screen.queryByText("重新读取")).toBeNull();
  expect(fetcher).toHaveBeenCalledTimes(4);
});
