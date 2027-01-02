import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { commands, type TagCandidate, type TagCandidatePage } from "../../ipc";
import { freezeDesktop } from "../../ipc/desktop";
import { BatchActions } from "../library/BatchActions";
import { createLibraryMock } from "../../mocks/libraryMock";
import { additionInput, addOne } from "./tagAddition";

let lifetime: AbortController;
afterEach(() => {
  cleanup();
  lifetime.abort();
  vi.restoreAllMocks();
  clearMocks();
});
const conflict = {
  code: "conflict",
  message: "数据存在冲突",
  detail: "选择已失效",
  retryable: false,
};
const field = () => screen.getByLabelText("Tag 名称");
const enter = (options = {}) =>
  fireEvent.keyDown(field(), { key: "Enter", ...options });
const edit = (value: string) => fireEvent.input(field(), { target: { value } });
const button = (name: string | RegExp) => screen.getByRole("button", { name });
const create = () => fireEvent.click(button("新建 Tag"));
const choose = (value: string) =>
  fireEvent.change(screen.getByLabelText("新建分类"), { target: { value } });
const confirm = () => button(/确认新建/u);
async function ready() {
  await waitFor(() => expect(confirm()).toHaveProperty("disabled", false));
}
function open() {
  lifetime = new AbortController();
  const mock = vi.fn(createLibraryMock(5, lifetime.signal));
  mockIPC(mock, { shouldMockEvents: true });
  const view = (workIds: number[]) => (
    <BatchActions workIds={workIds} clear={vi.fn()} refresh={0} />
  );
  const { rerender } = render(view([2, 3]));
  fireEvent.click(button("批量加 Tag"));
  const calls = (cmd: string) =>
    mock.mock.calls
      .filter(([name]) => name === cmd)
      .map(([, payload]) => payload);
  return {
    change: (ids: number[]) => rerender(view(ids)),
    calls,
    writes: () => [
      ...calls("works_add_tag"),
      ...calls("works_add_existing_tag"),
    ],
  };
}
function choice(id = 8): TagCandidate {
  const tag = {
    id,
    name: "旅行" + id,
    namespace: "content" as const,
    workCount: 0,
  };
  return {
    usage: {
      tag,
      works: 0,
      ipNames: null,
      aliases: [
        { id: 19, pattern: "出行", name: tag.name, namespace: tag.namespace },
      ],
      aliasOf: null,
      otherNames: ["出行"],
    },
    rawTags: ["other:出行"],
    matchedRawTags: ["other:出行"],
    matchedAliases: ["出行"],
    matchedName: false,
    matchedExactName: false,
    matchedTranslations: ["旅途"],
    selection: {
      name: tag.name,
      namespace: tag.namespace,
      token: "当前选择" + id,
      tagId: id,
    },
  };
}
function delay<T>() {
  let resolve!: (result: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

test("组字、空结果、未选、重复回车和失焦均无写入，只有新的主动选择提交", async () => {
  const { writes } = open();
  edit("待");
  await screen.findByRole("option", { name: /待读 · 个人/u });
  enter();
  enter({ repeat: true });
  fireEvent.keyDown(field(), { key: "ArrowDown" });
  enter({ isComposing: true });
  enter({ keyCode: 229 });
  enter({ repeat: true });
  fireEvent.compositionStart(field());
  enter();
  fireEvent.compositionEnd(field());
  await screen.findByRole("option", { name: /待读 · 个人/u });
  enter();
  fireEvent.keyDown(field(), { key: "ArrowUp" });
  fireEvent.blur(field());
  enter();
  edit("无结果");
  await screen.findByText("没有匹配的已有标签");
  enter();
  fireEvent.submit(field().closest("form")!);
  expect(writes()).toEqual([]);
  create();
  await screen.findByLabelText("新建分类");
  expect(confirm()).toHaveProperty("disabled", true);
  choose("content");
  await ready();
  expect(fireEvent.keyDown(confirm(), { key: "Enter" })).toBe(false);
  enter();
  expect(writes()).toEqual([]);
  fireEvent.keyDown(field(), { key: "Escape" });
  edit("待");
  await screen.findByRole("option", { name: /待读 · 个人/u });
  fireEvent.keyDown(field(), { key: "ArrowUp" });
  enter();
  enter();
  await waitFor(() => expect(screen.queryByLabelText("Tag 名称")).toBeNull());
  expect(writes()).toEqual([
    {
      args: {
        workIds: [2, 3],
        selection: {
          namespace: "personal",
          name: "待读",
          tagId: 3,
          token: expect.any(String),
        },
      },
    },
  ]);
  for (const workId of [1, 2, 3])
    expect(
      (await commands.workGet({ workId })).tags.some((t) => t.tag.id === 3),
    ).toBe(workId !== 1);
});

test("正式名由宿主核定，跨类、无目标模糊关键词和未确定原词均先显示，确认后变化须重新确认", async () => {
  const { writes, calls } = open();
  expect(additionInput("个人:\u0085Ａ\ufeff\u0085").name).toBe("Ａ\ufeff");
  edit("个人:\u0085待读\u0085");
  create();
  await screen.findByText(/此分类已有「待读」/u);
  expect(confirm()).toHaveProperty("disabled", true);
  choose("content");
  await ready();
  expect(screen.getByText("已有同名标签 · 个人 · 待读")).toBeTruthy();
  await commands.tagAliasesUpsert({
    id: null,
    pattern: "待读",
    namespace: "author",
    name: "另一个名字",
  });
  fireEvent.click(confirm());
  await screen.findByText(/请重新核对/u);
  expect(
    screen.getByText(/已有模糊关键词指向 作者 · 另一个名字/u),
  ).toBeTruthy();
  expect(writes()).toEqual([]);
  fireEvent.click(button("取消新建"));
  edit("内容:春天");
  create();
  await ready();
  expect(screen.getByText(/原词或译名 · other:spring · 待核实/u)).toBeTruthy();
  expect(calls("tags_candidates").at(-1)).toEqual({
    args: { namespace: null, query: "春天", cursor: null, limit: 200 },
  });
  fireEvent.click(confirm());
  await waitFor(() =>
    expect(writes()).toEqual([
      { args: { workIds: [2, 3], namespace: "content", name: "春天" } },
    ]),
  );
});

test.each(["tagsCandidates", "tagAliasesList", "localVocabulary"] as const)(
  "新建核对 %s 失败拒绝写，重试与提交前失败仍保留草稿",
  async (cmd) => {
    const { writes } = open();
    const read = vi.spyOn(commands, cmd).mockRejectedValueOnce(conflict);
    edit("作者:新标签");
    create();
    await screen.findByText(/选择已失效/u);
    expect(screen.queryByRole("button", { name: /确认新建/u })).toBeNull();
    fireEvent.click(button("重试核对"));
    await ready();
    read.mockRejectedValueOnce(conflict);
    fireEvent.click(confirm());
    await screen.findByText(/选择已失效/u);
    expect(writes()).toEqual([]);
    expect(field()).toHaveProperty("value", "作者:新标签");
    fireEvent.click(button("重试核对"));
    await ready();
    fireEvent.click(confirm());
    await waitFor(() => expect(writes()).toHaveLength(1));
  },
);

test.each(["取消", "范围", "关闭", "改稿", "窗口"] as const)(
  "确认后慢核对时%s，迟到不能续写",
  async (kind) => {
    const { change, writes } = open();
    edit("内容:新");
    create();
    await ready();
    const saved = await commands.tagAliasesList();
    const pending = delay<typeof saved>();
    const read = vi
      .spyOn(commands, "tagAliasesList")
      .mockReturnValueOnce(pending.promise);
    fireEvent.click(confirm());
    expect(read).toHaveBeenCalledTimes(1);
    if (kind === "取消") fireEvent.click(button("取消新建"));
    if (kind === "关闭") {
      fireEvent.keyDown(field(), { key: "Escape" });
      fireEvent.keyDown(field(), { key: "Escape" });
      fireEvent.click(button("批量加 Tag"));
    }
    if (kind === "范围") {
      change([3]);
      change([2, 3]);
    }
    if (kind === "改稿") {
      edit("改稿");
      edit("内容:新");
    }
    if (kind === "窗口") fireEvent.blur(window);
    await act(async () => pending.resolve(saved));
    expect(writes()).toEqual([]);
    expect(screen.queryByLabelText("新建分类")).toBeNull();
  },
);

test("快速改词、迟到、翻页冲突、重选与失效不回退创建", async () => {
  const { writes } = open();
  const pending = delay<TagCandidatePage>();
  const stale = {
    ...conflict,
    detail: "关联记录冲突：标签或名称对照已变化，请刷新后重新选择",
  };
  const load = vi
    .spyOn(commands, "tagsCandidates")
    .mockReturnValueOnce(pending.promise)
    .mockResolvedValueOnce({ items: [choice(8)], next: 92 })
    .mockRejectedValueOnce(stale)
    .mockResolvedValueOnce({ items: [choice(10)], next: 93 })
    .mockResolvedValueOnce({ items: [choice(11)], next: null });
  const add = vi
    .spyOn(commands, "worksAddExistingTag")
    .mockRejectedValueOnce(stale);
  edit("过期");
  await waitFor(() => expect(load).toHaveBeenCalledTimes(1));
  edit("出行");
  await screen.findByRole("option", {
    name: /旅行8.*模糊关键词 · 出行.*原词 · other:出行.*译名 · 旅途/u,
  });
  expect(screen.getByText(/手动添加不会解除屏蔽/u)).toBeTruthy();
  await act(async () => pending.resolve({ items: [choice(7)], next: null }));
  expect(screen.queryByText("旅行7")).toBeNull();
  fireEvent.keyDown(field(), { key: "ArrowDown" });
  fireEvent.click(button("下一页"));
  enter();
  await screen.findByText(/标签或名称规则已变化，请刷新后重新选择/u);
  expect(load.mock.calls[2][0].cursor).toBe(92);
  fireEvent.click(button("重试读取标签"));
  await screen.findByText("旅行10");
  expect(load.mock.calls[3][0].cursor).toBeNull();
  fireEvent.click(button("下一页"));
  await screen.findByText("旅行11");
  enter();
  expect(add).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("option", { name: /旅行11/u }));
  await screen.findByText(
    /标签或名称规则已变化，请刷新后重新选择.*请重新选择已有标签/u,
  );
  expect(add).toHaveBeenCalledExactlyOnceWith({
    workIds: [2, 3],
    selection: choice(11).selection,
  });
  enter();
  expect(writes()).toEqual([]);
  vi.spyOn(commands, "workAddExistingTag").mockRejectedValueOnce(conflict);
  await expect(
    addOne(2, { kind: "existing", tag: choice().selection }),
  ).rejects.toMatchObject({ message: conflict.detail });
});

test("窗口冻结时不发旧选择，范围切回不复用旧高亮", async () => {
  const { change, writes } = open();
  edit("待");
  await screen.findByRole("option", { name: /待读 · 个人/u });
  fireEvent.keyDown(field(), { key: "ArrowDown" });
  const thaw = freezeDesktop();
  try {
    enter();
    expect(writes()).toEqual([]);
  } finally {
    thaw();
  }
  change([3]);
  change([2, 3]);
  enter();
  expect(writes()).toEqual([]);
});

test("按住新建确认时切换分类再切回，旧按下无效，独立确认只写一次", async () => {
  const { writes } = open();
  edit("角色:小山");
  create();
  await ready();
  const button = confirm();
  const point = { bubbles: true, cancelable: true, clientX: 252, clientY: 303 };
  fireEvent(button, new MouseEvent("pointerdown", point));
  fireEvent.mouseDown(button, point);
  choose("content");
  choose("character");
  fireEvent(button, new MouseEvent("pointerup", point));
  fireEvent.mouseUp(button, point);
  expect(fireEvent.click(button, { ...point, detail: 1 })).toBe(false);
  expect(writes()).toEqual([]);
  fireEvent.click(button);
  fireEvent.click(button);
  await waitFor(() =>
    expect(writes()).toEqual([
      { args: { workIds: [2, 3], namespace: "character", name: "小山" } },
    ]),
  );
});

test("新建时核对原词去掉来源前缀的同写法，屏蔽不推断自动导入", async () => {
  open();
  const vocabulary = await commands.localVocabulary({
    libraryUid: "a".repeat(32),
  });
  const raw = vocabulary.rows.find((t) => t.rawTag === "artist:haru")!;
  vi.spyOn(commands, "localVocabulary").mockResolvedValue({
    ...vocabulary,
    rows: [{ ...raw, status: "blocked" }],
  });
  edit("个人:Ｈａｒｕ");
  create();
  await ready();
  expect(screen.getByText("原词或译名 · artist:haru（已屏蔽）")).toBeTruthy();
});

test("分类与完整写法同时命中，按组展示，分路续页，回首页，合并同一目标并只提交所选凭据", async () => {
  const { writes } = open();
  const item = choice(5);
  item.usage.tag.namespace = item.selection.namespace = "group";
  const first = { items: [item], next: 41 };
  const alt = {
    items: [
      { ...item, selection: { ...item.selection, token: "另一票" } },
      choice(7),
    ],
    next: 91,
  };
  const load = vi
    .spyOn(commands, "tagsCandidates")
    .mockResolvedValueOnce(first)
    .mockRejectedValueOnce(conflict)
    .mockResolvedValueOnce(first)
    .mockResolvedValueOnce(alt)
    .mockResolvedValueOnce({ items: [item], next: null })
    .mockResolvedValueOnce({ items: [choice(8)], next: 93 })
    .mockResolvedValueOnce({ items: [choice(9)], next: null })
    .mockResolvedValueOnce(first)
    .mockResolvedValueOnce(alt);
  edit("group:出行");
  await screen.findByText(/选择已失效/u);
  enter();
  expect(screen.queryByRole("option", { name: /旅行/u })).toBeNull();
  fireEvent.click(button("重试读取标签"));
  await screen.findByText("旅行7");
  const rows = screen.getAllByRole("option", { name: /旅行/u });
  expect(rows).toHaveLength(2);
  expect(rows[0].textContent).toContain("旅行7");
  expect(rows[1].textContent).toMatch(/按分类.*完整写法/u);
  fireEvent.keyDown(field(), { key: "ArrowUp" });
  expect(field().getAttribute("aria-activedescendant")).toBe(rows[1].id);
  fireEvent.click(button("下一页"));
  await screen.findByText("旅行8");
  enter();
  fireEvent.click(button("下一页"));
  await screen.findByText("旅行9");
  enter();
  expect(
    load.mock.calls.slice(2).map(([x]) => [x.namespace, x.query, x.cursor]),
  ).toEqual([
    ["group", "出行", null],
    [null, "group:出行", null],
    ["group", "出行", 41],
    [null, "group:出行", 91],
    [null, "group:出行", 93],
  ]);
  fireEvent.click(button("回到首页"));
  await screen.findByText("旅行7");
  enter();
  expect(writes()).toEqual([]);
  const add = vi
    .spyOn(commands, "worksAddExistingTag")
    .mockRejectedValueOnce(conflict);
  fireEvent.keyDown(field(), { key: "ArrowDown" });
  fireEvent.keyDown(field(), { key: "ArrowDown" });
  enter();
  await screen.findByText(/选择已失效/u);
  expect(add).toHaveBeenCalledWith({
    workIds: [2, 3],
    selection: item.selection,
  });
  expect(writes()).toEqual([]);
});

test("新建冲突保留大小写不同的目标证据，取消和再核对都不写，提交仍用原稿", async () => {
  const { writes } = open();
  const rules = [
    { id: 50, namespace: "ip" as const, pattern: "orb", name: "night sky" },
    { id: 51, namespace: "ip" as const, pattern: "ip:orb", name: "Night Sky" },
  ];
  const aliases = vi.spyOn(commands, "tagAliasesList").mockResolvedValue(rules);
  edit("ip:orb");
  create();
  await screen.findByText("已有模糊关键词指向 IP · night sky");
  expect(
    screen.getByText("「ip:orb」已有模糊关键词指向 IP · Night Sky"),
  ).toBeTruthy();
  fireEvent.click(button("取消新建"));
  expect(writes()).toEqual([]);
  create();
  await ready();
  aliases.mockResolvedValue([rules[0], { ...rules[1], name: "night sky" }]);
  fireEvent.click(confirm());
  await screen.findByText(/请重新核对/u);
  expect(writes()).toEqual([]);
  expect(screen.getByText("已有模糊关键词指向 IP · night sky")).toBeTruthy();
  expect(screen.queryByText(/「ip:orb」已有模糊关键词/u)).toBeNull();
  await ready();
  fireEvent.click(confirm());
  await waitFor(() =>
    expect(writes()).toEqual([
      { args: { workIds: [2, 3], namespace: "ip", name: "orb" } },
    ]),
  );
});

test("前缀和字面同名及无目标模糊关键词核对，切写法中断旧确认，完整写法必须另选分类", async () => {
  const { writes } = open();
  await commands.workAddTag({
    workId: 4,
    namespace: "personal",
    name: "group:山社",
  });
  await commands.workAddTag({ workId: 4, namespace: "group", name: "山社" });
  await commands.tagAliasesUpsert({
    id: null,
    namespace: "author",
    name: "旧名",
    pattern: "group:山社",
  });
  edit("group:山社");
  await screen.findByRole("option", { name: /山社 · 汉化组/u });
  expect(
    screen.getByRole("option", { name: /group:山社 · 个人/u }),
  ).toBeTruthy();
  enter();
  create();
  await screen.findByText(/此分类已有「山社」/u);
  expect(screen.getByText(/已有模糊关键词指向 作者 · 旧名/u)).toBeTruthy();
  const mode = (value: string) =>
    fireEvent.change(screen.getByLabelText("新建写法"), { target: { value } });
  mode("literal");
  await screen.findByText("已有同名标签 · 个人 · group:山社");
  expect(confirm()).toHaveProperty("disabled", true);
  choose("personal");
  expect(confirm()).toHaveProperty("disabled", true);
  choose("content");
  await ready();
  const saved = await commands.tagAliasesList(),
    pending = delay<typeof saved>();
  vi.spyOn(commands, "tagAliasesList").mockReturnValueOnce(pending.promise);
  fireEvent.click(confirm());
  mode("prefix");
  mode("literal");
  await act(async () => pending.resolve(saved));
  expect(writes()).toEqual([]);
  expect(confirm()).toHaveProperty("disabled", true);
  choose("content");
  await ready();
  fireEvent.click(confirm());
  await waitFor(() =>
    expect(writes()).toEqual([
      { args: { workIds: [2, 3], namespace: "content", name: "group:山社" } },
    ]),
  );
});

test("等待、空结果、错误与续页请求期间首个 Escape 只收候选，迟到不复开，二次再退批量", async () => {
  const { writes } = open();
  const pending = delay<TagCandidatePage>();
  const load = vi
    .spyOn(commands, "tagsCandidates")
    .mockResolvedValueOnce({ items: [], next: null })
    .mockRejectedValueOnce(conflict)
    .mockResolvedValueOnce({ items: [choice()], next: 31 })
    .mockReturnValueOnce(pending.promise);
  const esc = () => fireEvent.keyDown(field(), { key: "Escape" });
  const close = (value: string) => {
    esc();
    expect(field()).toHaveProperty("value", value);
    expect(screen.queryByText(/正在查找|没有匹配|未能读取已有/u)).toBeNull();
  };
  edit("等");
  close("等");
  edit("空");
  await screen.findByText(/没有匹配/u);
  close("空");
  edit("错");
  await screen.findByText(/未能读取已有/u);
  close("错");
  edit("页");
  await screen.findByRole("option", { name: /旅行/u });
  fireEvent.click(button("下一页"));
  await waitFor(() => expect(load).toHaveBeenCalledTimes(4));
  close("页");
  await act(async () => pending.resolve({ items: [choice()], next: null }));
  expect(screen.queryByRole("option", { name: /旅行/u })).toBeNull();
  esc();
  expect(screen.queryByLabelText("Tag 名称")).toBeNull();
  expect(writes()).toEqual([]);
});

test("文字所在表单可接焦而不新增 Tab 停靠，移出至无焦点处也取消慢确认", async () => {
  const { writes } = open();
  edit("内容:海风");
  create();
  await ready();
  const saved = await commands.localVocabulary({ libraryUid: "a".repeat(32) });
  const pending = delay<typeof saved>();
  vi.spyOn(commands, "localVocabulary").mockReturnValueOnce(pending.promise);
  fireEvent.click(confirm());
  const form = screen.getByText("新建「海风」").closest("form")!;
  expect(form.getAttribute("tabindex")).toBe("-1");
  act(() => form.focus());
  expect(document.activeElement).toBe(form);
  expect(screen.getByText(/正在核对/u)).toBeTruthy();
  act(() => form.blur());
  await act(async () => pending.resolve(saved));
  expect(screen.queryByText(/正在核对/u)).toBeNull();
  expect(field()).toHaveProperty("value", "内容:海风");
  expect(writes()).toEqual([]);
});

test("双路跨页只展示新身份，重合中页可继续，末页结束，返回首页重读新票", async () => {
  const { writes } = open();
  const again = choice(2);
  again.selection.token = "重读后";
  const read = vi
    .spyOn(commands, "tagsCandidates")
    .mockResolvedValueOnce({ items: [choice(1)], next: 21 })
    .mockResolvedValueOnce({ items: [choice(2), choice(3)], next: null })
    .mockResolvedValueOnce({ items: [choice(2)], next: 72 })
    .mockResolvedValueOnce({ items: [choice(1), choice(4)], next: 95 })
    .mockResolvedValueOnce({ items: [choice(3)], next: null })
    .mockResolvedValueOnce({ items: [], next: null })
    .mockResolvedValueOnce({ items: [again], next: null });
  edit("内容:出行");
  await screen.findByText("旅行2");
  fireEvent.keyDown(field(), { key: "ArrowDown" });
  fireEvent.click(button("下一页"));
  await screen.findByText(/本页没有新标签，可继续翻页/u);
  expect(read).toHaveBeenCalledTimes(3);
  expect(screen.queryByRole("listbox")).toBeNull();
  enter();
  fireEvent.click(button("下一页"));
  await screen.findByText("旅行4");
  expect(screen.getAllByRole("option", { name: /旅行/u })).toHaveLength(1);
  fireEvent.click(button("下一页"));
  await screen.findByText(/已显示全部匹配标签/u);
  expect(screen.queryByRole("button", { name: "下一页" })).toBeNull();
  expect(screen.queryByRole("listbox")).toBeNull();
  enter();
  expect(writes()).toEqual([]);
  fireEvent.click(button("回到首页"));
  await screen.findByText("旅行2");
  expect(read.mock.calls.map(([a]) => a.cursor)).toEqual([
    null,
    null,
    21,
    72,
    95,
    null,
    null,
  ]);
  const add = vi
    .spyOn(commands, "worksAddExistingTag")
    .mockRejectedValueOnce(conflict);
  fireEvent.keyDown(field(), { key: "ArrowDown" });
  enter();
  await screen.findByText(/选择已失效.*请重新选择已有标签/u);
  expect(add).toHaveBeenCalledExactlyOnceWith({
    workIds: [2, 3],
    selection: again.selection,
  });
  expect(writes()).toEqual([]);
});

test("双路中页错误从首页重读，换词换类后旧续页不能覆盖新结果", async () => {
  const { writes } = open();
  const pending = delay<TagCandidatePage>();
  const first = { items: [choice(2)], next: 42 };
  const empty = { items: [], next: null };
  const read = vi
    .spyOn(commands, "tagsCandidates")
    .mockResolvedValueOnce(first)
    .mockResolvedValueOnce(empty)
    .mockRejectedValueOnce(conflict)
    .mockResolvedValueOnce(first)
    .mockResolvedValueOnce(empty)
    .mockReturnValueOnce(pending.promise)
    .mockResolvedValueOnce({ items: [choice(2)], next: null });
  edit("内容:出行");
  await screen.findByText("旅行2");
  fireEvent.click(button("下一页"));
  await screen.findByText(/选择已失效/u);
  fireEvent.click(button("重试读取标签"));
  await screen.findByText("旅行2");
  expect(read.mock.calls.slice(3).map(([a]) => a.cursor)).toEqual([null, null]);
  fireEvent.click(button("下一页"));
  await waitFor(() => expect(read).toHaveBeenCalledTimes(6));
  edit("旅行");
  fireEvent.change(screen.getByLabelText("Tag 命名空间"), {
    target: { value: "content" },
  });
  await screen.findByText("旅行2");
  expect(read.mock.calls.at(-1)?.[0]).toMatchObject({
    namespace: "content",
    query: "旅行",
    cursor: null,
  });
  await act(async () => pending.resolve({ items: [choice(6)], next: null }));
  expect(screen.queryByText("旅行6")).toBeNull();
  expect(screen.getByText("旅行2")).toBeTruthy();
  enter();
  expect(writes()).toEqual([]);
});

test.each(["已有", "新建"])(
  "%s提交拒绝，首按只收候选，原地保稿再选",
  async (kind) => {
    const { writes } = open();
    const existing = kind === "已有";
    const value = existing ? "待" : "内容:海风";
    const submit = vi
      .spyOn(commands, existing ? "worksAddExistingTag" : "worksAddTag")
      .mockRejectedValueOnce(conflict);
    edit(value);
    if (existing) {
      await screen.findByText("待读");
      fireEvent.keyDown(field(), { key: "ArrowDown" });
      enter();
    } else {
      create();
      await ready();
      fireEvent.click(confirm());
    }
    await screen.findByText(/未能添加|未能新建/u);
    expect(submit).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(field());
    await screen.findByText(existing ? "待读" : "没有匹配的已有标签");
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(
      screen.queryByText(existing ? "待读" : "没有匹配的已有标签"),
    ).toBeNull();
    expect(field()).toHaveProperty("value", value);
    expect(document.activeElement).toBe(field());
    expect(writes()).toEqual([]);
    fireEvent.click(field());
    if (existing) {
      fireEvent.click(await screen.findByText("待读"));
    } else {
      create();
      await ready();
      fireEvent.click(confirm());
    }
    await waitFor(() => expect(screen.queryByLabelText("Tag 名称")).toBeNull());
    expect(submit).toHaveBeenCalledTimes(2);
    expect(writes()).toHaveLength(1);
  },
);

test.each(["留在原处", "失焦后返回", "窗口失焦", "切换范围"])(
  "新建等待回执时%s，原请求不抢焦或污染新范围",
  async (action) => {
    const { change, writes } = open();
    const pending = delay<void>();
    const submit = vi
      .spyOn(commands, "worksAddTag")
      .mockImplementationOnce(async () => {
        await pending.promise;
        throw conflict;
      });
    edit("内容:海风");
    create();
    await ready();
    fireEvent.click(confirm());
    await waitFor(() => expect(submit).toHaveBeenCalledTimes(1));
    expect(document.activeElement).toBe(field());
    if (action === "窗口失焦") fireEvent.blur(window);
    if (action === "失焦后返回") {
      act(() => field().blur());
      act(() => field().focus());
    }
    if (action === "切换范围") {
      change([3]);
      change([2, 3]);
    }
    await act(async () => pending.resolve());
    expect(field()).toHaveProperty("value", "内容:海风");
    expect(document.activeElement).toBe(field());
    expect(writes()).toEqual([]);
    if (action === "切换范围")
      expect(screen.queryByText(/未能新建/u)).toBeNull();
    else expect(screen.getByText(/未能新建/u)).toBeTruthy();
    if (action === "留在原处") await screen.findByText("没有匹配的已有标签");
    else {
      expect(screen.queryByText(/正在查找|没有匹配/u)).toBeNull();
      fireEvent.click(field());
      await screen.findByText("没有匹配的已有标签");
    }
  },
);
