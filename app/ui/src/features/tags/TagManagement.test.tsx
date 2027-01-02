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
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../../App";
import { displayTagName } from "../detail/tagNames";
import { tagRuleError } from "./tagRuleErrors";
import {
  commands,
  EVENTS,
  type TagDto,
  type TagCandidate,
  type TagDeletePreview,
  type IpcError,
  type LocalTerm,
} from "../../ipc";
import { samplePrefix } from "../../mocks/desktop";
import { createLibraryMock } from "../../mocks/libraryMock";
import { emitMockEvent } from "../../ipc/mockEvents";
import { freezeDesktop } from "../../ipc/desktop";
import { syncFilterTag } from "../library/useLibraryFilters";
import { defaultLibraryQuery, writeLibraryQuery } from "../../state/uiPrefs";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { resolve, reject, promise };
}
let lifetime = new AbortController();
afterEach(() => {
  vi.useRealTimers();
  cleanup();
  lifetime.abort();
  clearMocks();
  vi.restoreAllMocks();
  localStorage.clear();
});

const queryKey = samplePrefix + "libraryQuery";
const labelKey = samplePrefix + "libraryTagLabels";
const readQuery = () => JSON.parse(localStorage.getItem(queryKey) ?? "null");
const readLabels = () => JSON.parse(localStorage.getItem(labelKey) ?? "null");
const retired: TagDto = {
  namespace: "personal",
  id: 4,
  name: "读完",
  workCount: 0,
};
const other: TagDto = {
  namespace: "author",
  id: 1,
  name: "示例作者",
  workCount: 3,
};
const conflict: IpcError = {
  code: "conflict",
  message: "数据存在冲突",
  detail: "关联记录冲突：仍有手动否决记录",
  retryable: false,
};
const button = (name: string) => screen.getByRole("button", { name });
const click = (name: string) => fireEvent.click(button(name));
const find = (name: string) => screen.findByRole("button", { name });
const expand = "个人：读完 的写法";
const remove = "删除正式标签 个人 · 读完";
const action = "确认删除";
const pending = "删除正式标签";
function mount() {
  lifetime = new AbortController();
  const mock = createLibraryMock(3, lifetime.signal);
  const invoke = vi.fn(mock);
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  return invoke;
}
function start(mode: "include" | "exclude" = "exclude") {
  localStorage.setItem(
    queryKey,
    JSON.stringify({
      text: "原文",
      formats: ["cbz"],
      includeTags: mode === "include" ? [1, 4] : [1],
      excludeTags: mode === "exclude" ? [4] : [],
    }),
  );
  localStorage.setItem(labelKey, JSON.stringify([other, retired]));
  return mount();
}
async function show() {
  click("Tag 管理");
  click("词库与规则");
  fireEvent.click(await find(expand));
  // 删除从展开区移至主行，仍须等展开内容的初始读取完成后再进入预检场景。
  await find("增加模糊关键词 " + retired.name);
  expect(button(remove).closest("tr")).toBe(button(expand).closest("tr"));
  await waitFor(() => expect(button(remove)).toHaveProperty("disabled", false));
}
async function check() {
  click(remove);
  await find(action);
}
function clean() {
  expect(readQuery()).toMatchObject({
    formats: ["cbz"],
    includeTags: [1],
    excludeTags: [],
  });
  expect(readLabels()).toEqual([other]);
}

test.each(["include", "exclude"] as const)(
  "确认前不删除，成功清理 %s、本库历史和标签名，重开不跟随同号新词",
  async (mode) => {
    const invoke = start(mode);
    localStorage.setItem("other.libraryQuery", "untouched");
    click("资料库");
    const search = await screen.findByRole("combobox", { name: "搜索作品" });
    await screen.findByRole("button", { name: /移除条件 .*个人：读完/ });
    fireEvent.change(search, { target: { value: "防抖中的文字" } });
    await show();
    const preview = vi.spyOn(commands, "tagsDeletePreview");
    const submit = vi.spyOn(commands, "tagsDelete");
    await check();
    const modal = screen.getByRole("dialog", { name: pending });
    expect(modal.textContent).toContain("个人 · 读完");
    expect(modal.textContent).toContain("备份");
    expect(modal.textContent).toContain("无法撤销");
    expect(document.activeElement).toBe(within(modal).getByText("取消"));
    click("取消");
    expect(submit).not.toHaveBeenCalled();
    expect(readLabels()).toContainEqual(retired);
    await check();
    const plan = await preview.mock.results[1].value;
    expect(plan.token).not.toBe((await preview.mock.results[0].value).token);
    click(action);
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: expand })).toBeNull(),
    );
    expect(submit).toHaveBeenCalledExactlyOnceWith({
      ...plan,
      confirmed: true,
    });
    expect(
      invoke.mock.calls.some(
        ([cmd]) => cmd === "tags_change" || cmd === "work_remove_tag",
      ),
    ).toBe(false);
    clean();
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: pending })).toBeNull(),
    );
    fireEvent.mouseDown(window, { button: 3 });
    expect(
      await screen.findByRole("combobox", { name: "搜索作品" }),
    ).toHaveProperty("value", "防抖中的文字");
    expect(
      screen.queryByRole("button", { name: /移除条件 .*读完/ }),
    ).toBeNull();
    clean();
    fireEvent.mouseDown(window, { button: 4 });
    await find("作者：示例作者 的写法");
    clean();
    cleanup();
    const list = commands.tagsList;
    vi.spyOn(commands, "tagsList").mockImplementation(async (args) => [
      ...(await list(args)),
      { ...retired, name: "同号新词" },
    ]);
    render(<App />);
    click("资料库");
    await find("移除条件 包含 作者：示例作者");
    expect(
      screen.queryByRole("button", { name: /移除条件 .*(读完|同号新词)/ }),
    ).toBeNull();
    clean();
    expect(localStorage.getItem("other.libraryQuery")).toBe("untouched");
  },
);

test("预检取消和侧键返回丢弃迟到回执，拒绝显示具体原因且不能换证", async () => {
  const invoke = start();
  const response = deferred<TagDeletePreview>();
  const preview = vi
    .spyOn(commands, "tagsDeletePreview")
    .mockReturnValueOnce(response.promise)
    .mockRejectedValueOnce(conflict);
  await show();
  click(remove);
  const snapshot = preview.mock.calls[0][0];
  fireEvent.mouseDown(window, { button: 3 });
  await act(async () =>
    response.resolve({ selection: snapshot, token: "late" }),
  );
  expect(screen.queryByRole("dialog", { name: pending })).toBeNull();
  click(remove);
  await screen.findByText(/仍有手动否决记录/);
  expect(screen.queryByRole("button", { name: action })).toBeNull();
  expect(preview.mock.calls).toEqual([[snapshot], [snapshot]]);
  expect(
    invoke.mock.calls.filter(([cmd]) => cmd === "tags_candidates"),
  ).toHaveLength(1);
  expect(
    invoke.mock.calls.filter(([cmd]) => cmd === "tags_delete"),
  ).toHaveLength(0);
  expect(readLabels()).toContainEqual(retired);
});

test("预检返回其他身份及超过五分钟的确认均不提交", async () => {
  start();
  const preview = vi
    .spyOn(commands, "tagsDeletePreview")
    .mockImplementationOnce(async (selection) => ({
      selection: { ...selection, token: "another" },
      token: "not-for-this-row",
    }));
  const submit = vi.spyOn(commands, "tagsDelete");
  await show();
  click(remove);
  await screen.findByText(/预检对象已变化/);
  click("关闭");
  await check();
  const now = Date.now();
  const time = vi.spyOn(Date, "now").mockReturnValue(now + 301000);
  click(action);
  time.mockRestore();
  await screen.findByText(/预检已过期/);
  expect(submit).not.toHaveBeenCalled();
  expect(preview).toHaveBeenCalledTimes(2);
  expect(readLabels()).toContainEqual(retired);
});

test("提交期间关窗和重复激活不重发，拒绝保留原筛选，新预检才可再提交", async () => {
  start();
  const response = deferred<null>();
  const submit = vi
    .spyOn(commands, "tagsDelete")
    .mockReturnValueOnce(response.promise);
  await show();
  await check();
  const confirm = button(action);
  fireEvent.click(confirm);
  fireEvent.click(confirm);
  clean();
  fireEvent.mouseDown(window, { button: 3 });
  expect(button("取消")).toHaveProperty("disabled", true);
  expect(submit).toHaveBeenCalledTimes(1);
  await act(async () => response.reject(conflict));
  await screen.findByText(/仍有手动否决记录/);
  expect(readQuery().excludeTags).toEqual([4]);
  expect(readLabels()).toContainEqual(retired);
  click("关闭");
  await check();
  click(action);
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: expand })).toBeNull(),
  );
  expect(submit).toHaveBeenCalledTimes(2);
  expect(submit.mock.calls[1][0].token).not.toBe(submit.mock.calls[0][0].token);
  clean();
});

test.each([queryKey, labelKey, "freeze"])(
  "筛选存储中断或切库准备时拒发删除 %s",
  async (key) => {
    start();
    const submit = vi.spyOn(commands, "tagsDelete");
    await show();
    await check();
    const set = localStorage.setItem.bind(localStorage);
    const storage = vi
      .spyOn(localStorage, "setItem")
      .mockImplementation((k: string, v: string) => {
        if (k === key) throw new Error("no space");
        set(k, v);
      });
    const resume = key === "freeze" ? freezeDesktop() : undefined;
    try {
      click(action);
      await screen.findByText(/未发送删除请求/);
      expect(submit).not.toHaveBeenCalled();
      expect(readLabels()).toContainEqual(retired);
      expect(readQuery().excludeTags).toEqual([4]);
    } finally {
      storage.mockRestore();
      resume?.();
    }
  },
);

test("提交后重载丢失回执，旧库已移除待删编号，其他筛选保留", async () => {
  start();
  const response = deferred<null>();
  const submit = vi
    .spyOn(commands, "tagsDelete")
    .mockReturnValueOnce(response.promise);
  await show();
  await check();
  click(action);
  clean();
  cleanup();
  render(<App />);
  click("资料库");
  await find("移除条件 包含 作者：示例作者");
  clean();
  await act(async () => response.resolve(null));
  clean();
  expect(submit).toHaveBeenCalledTimes(1);
});

test("纯同步只移除目标编号，改名合并仍保留包含优先", () => {
  const state = {
    ready: true,
    tags: [other, retired],
    query: { ...defaultLibraryQuery, includeTags: [1], excludeTags: [4] },
  };
  expect(syncFilterTag(state, { from: retired, to: null })).toMatchObject({
    tags: [other],
    query: { includeTags: [1], excludeTags: [] },
  });
  expect(syncFilterTag(state, { from: other, to: retired })).toMatchObject({
    tags: [retired],
    query: { includeTags: [4], excludeTags: [] },
  });
  const newState = { ...state, tags: [other, { ...retired, name: "新词" }] };
  expect(syncFilterTag(newState, { from: retired, to: null })).toBe(newState);
  expect(state.tags).toEqual([other, retired]);
});

test.each([
  ["ip", "arknights", "Arknights"],
  ["ip", "state of play", "State of Play"],
  ["ip", "State of play", "State of Play"],
  ["ip", "night sky", "Night Sky"],
  ["ip", "the lord of the rings", "The Lord of the Rings"],
  ["ip", "an apple And a pear", "An Apple and a Pear"],
  ["ip", "in or out of", "In or Out Of"],
  [
    "ip",
    "  eBay: iDOL  and ARKNIGHTS in space!  ",
    "  eBay: iDOL  and ARKNIGHTS in Space!  ",
  ],
  ["ip", "king's road – rock’n’roll", "King's Road – Rock’n’roll"],
  ["ip", "明日方舟 · state of play / café", "明日方舟 · State of Play / café"],
  ["ip", "in the sky: on a hill", "In the Sky: on a Hill"],
  ["content", "state of play", "state of play"],
  ["ip", "明日方舟", "明日方舟"],
  ["ip", "iDOL", "iDOL"],
  ["ip", "eBay", "eBay"],
  ["ip", "ARKNIGHTS", "ARKNIGHTS"],
  ["author", "arknights", "arknights"],
])("仅为 IP 普通英文词应用标题格式 %s %s", (ns, raw, expected) => {
  expect(displayTagName(ns, raw)).toBe(expected);
});

test("重复关键词冲突更新文案并保留源错误", () => {
  const error = { ...conflict, detail: "关联记录冲突：已有相同写法的别名" };
  expect(tagRuleError(error)).toMatchObject({
    detail: "已有相同写法的模糊关键词",
  });
  expect(error.detail).toBe("关联记录冲突：已有相同写法的别名");
});

test("改名冲突只兼容固定文案，保留关键词原文", () => {
  const detail = "这个名称已设为忽略，请先检查别名规则。";
  expect(tagRuleError({ ...conflict, message: detail, detail })).toMatchObject({
    message: "这个名称已设为忽略，请先检查模糊关键词规则。",
    detail: "这个名称已设为忽略，请先检查模糊关键词规则。",
  });
  const dynamic = { ...conflict, detail: "『用户别名』已是『原词对照』的名字" };
  expect(tagRuleError(dynamic)).toBe(dynamic);
});

test.each([
  ["ip", "author", "night sky", "night sky"],
  ["author", "ip", "state of play", "State of Play"],
  ["ip", "ip", "night sky", "Night Sky"],
  ["ip", null, "night sky", "night sky"],
] as const)(
  "合并提示只按已知目标分类显示 %s → %s",
  async (namespace, to, name, expected) => {
    const source = { ...other, namespace, name: "来源" };
    vi.spyOn(commands, "tagsCandidates").mockResolvedValue({
      items: [
        {
          usage: {
            tag: source,
            works: 1,
            aliases: [],
            otherNames: [],
            ipNames: null,
            aliasOf: name,
          },
          rawTags: [],
          matchedName: false,
          matchedExactName: false,
          matchedAliases: [],
          matchedRawTags: [],
          matchedTranslations: [],
          selection: {
            tagId: source.id,
            name: source.name,
            namespace,
            token: "source-token",
          },
        },
      ],
      next: null,
    });
    vi.spyOn(commands, "tagAliasesList").mockResolvedValue([
      { id: 8, namespace: "ip", name, pattern: "无关写法" },
      { id: 9, namespace: "ip", name: "其他目标", pattern: "另一个来源" },
      ...(to ? [{ id: 10, pattern: "来源", namespace: to, name }] : []),
    ]);
    const lookup = vi.spyOn(commands, "tagsList").mockResolvedValue([]);
    const change = vi.spyOn(commands, "tagsChange");
    mount();
    click("Tag 管理");
    click("词库与规则");
    const hint = await screen.findByText("可以合并到 " + expected);
    expect(hint.title).toBe(expected);
    expect(lookup).not.toHaveBeenCalled();
    fireEvent.click(await find("合并 来源"));
    if (to)
      await waitFor(() =>
        expect(lookup).toHaveBeenCalledWith({
          namespace: to,
          prefix: name,
          limit: 50,
        }),
      );
    else expect(lookup).not.toHaveBeenCalled();
    const dialog = await screen.findByRole("dialog", {
      name: "选择要合并到的 Tag",
    });
    expect(within(dialog).getByRole("searchbox")).toHaveProperty("value", name);
    expect(change).not.toHaveBeenCalled();
  },
);

test("次级写法没有独立合并目标时只显示匹配提示，原词和模糊关键词仍可编辑", async () => {
  const tag = { ...other, namespace: "ip" as const, name: "明日方舟" };
  const candidate: TagCandidate = {
    usage: {
      tag,
      works: 3,
      aliases: ["mrfz", "粥", "舟"].map((pattern, id) => ({
        id,
        pattern,
        namespace: tag.namespace,
        name: tag.name,
      })),
      otherNames: ["Arknights", "アークナイツ", "MRFZ", "方舟", "方舟"],
      ipNames: null,
      aliasOf: null,
    },
    rawTags: [
      "parody:arknights",
      "parody:アークナイツ",
      "parody:明日方舟",
      "ip:ARKNIGHTS",
      "ip:MRFZ",
      "ip:arknights",
    ],
    matchedName: false,
    matchedExactName: false,
    matchedAliases: ["mrfz"],
    matchedRawTags: ["parody:arknights"],
    matchedTranslations: ["ARKNIGHTS", "方舟"],
    selection: {
      tagId: tag.id,
      name: tag.name,
      namespace: tag.namespace,
      token: "synthetic-ip",
    },
  };
  vi.spyOn(commands, "tagsCandidates").mockResolvedValue({
    items: [candidate],
    next: null,
  });
  const invoke = mount();
  click("Tag 管理");
  click("词库与规则");
  const toggle = await find("IP：明日方舟 的写法");
  const preview = toggle.querySelector("small")!;
  expect(preview.textContent).toBe(
    "Arknights | アークナイツ | MRFZ | 粥 | 舟 | 方舟",
  );
  expect(preview.title).toBe(preview.textContent);
  const actions = button("合并到… 明日方舟").closest("td")!;
  expect(within(actions).queryByText(/可以合并到/)).toBeNull();
  expect(
    within(actions).queryByRole("button", { name: "合并 明日方舟" }),
  ).toBeNull();
  expect(within(actions).getByText(/匹配模糊关键词/).title).toBe(
    "模糊关键词 · mrfz | 原词 · parody:arknights | 译名 · ARKNIGHTS | 译名 · 方舟",
  );
  fireEvent.click(preview);
  await find("parody:arknights");
  expect(button("parody:arknights").textContent).toBe("Arknights");
  expect(button("ip:ARKNIGHTS").textContent).toBe("ARKNIGHTS");
  expect(button("ip:arknights").textContent).toBe("Arknights");
  expect(button("mrfz").textContent).toBe("mrfz");
  for (const raw of candidate.rawTags) expect(button(raw)).toBeTruthy();
  for (const { pattern } of candidate.usage.aliases)
    expect(button(pattern)).toBeTruthy();
  expect(screen.getByText("其他名字").parentElement?.textContent).toBe(
    "其他名字方舟",
  );
  fireEvent.click(button("parody:arknights"));
  expect(
    await screen.findByRole("searchbox", { name: "查找原名称或显示名称" }),
  ).toHaveProperty("value", "parody:arknights");
  expect(invoke).not.toHaveBeenCalledWith("tags_change", expect.anything());
});

test("仅有合并建议和译名命中时第二行仍留空", async () => {
  vi.spyOn(commands, "tagsCandidates").mockResolvedValue({
    items: [
      {
        usage: {
          tag: other,
          works: 0,
          aliases: [],
          otherNames: [],
          ipNames: null,
          aliasOf: "合成目标",
        },
        rawTags: [],
        matchedName: false,
        matchedExactName: false,
        matchedAliases: [],
        matchedRawTags: [],
        matchedTranslations: ["命中译名"],
        selection: {
          tagId: other.id,
          name: other.name,
          namespace: other.namespace,
          token: "empty",
        },
      },
    ],
    next: null,
  });
  mount();
  click("Tag 管理");
  click("词库与规则");
  const toggle = await find("作者：示例作者 的写法");
  expect(toggle.querySelector("small")?.textContent).toBe("");
  expect(screen.getByText("可以合并到 合成目标")).toBeTruthy();
  expect(screen.getByText("匹配译名 · 命中译名")).toBeTruthy();
  fireEvent.click(toggle.querySelector("small")!);
  expect(await screen.findByText("命中译名")).toBeTruthy();
});

test("分类同名只有各自一条，来源原词、译名和模糊关键词命中同一主行，已屏蔽和待对应仍可查", async () => {
  const content: TagDto = {
    id: 100,
    namespace: "content",
    name: "旅行",
    workCount: 0,
  };
  const author: TagDto = {
    ...content,
    id: 101,
    namespace: "author",
    workCount: 7,
  };
  const alias = {
    id: 8,
    namespace: content.namespace,
    name: "旅行",
    pattern: "旅游",
  };
  const known: LocalTerm = {
    rawTag: "other:出行",
    status: "mapped",
    target: content,
    namespace: "content",
    name: "旅行",
    workCount: 10,
    candidates: [],
    translation: "出门",
  };
  const words: LocalTerm[] = [
    known,
    { ...known, status: "blocked", rawTag: "other:足迹" },
    {
      ...known,
      status: "ambiguous",
      rawTag: "other:远方",
      target: null,
      candidates: [author, content],
    },
    {
      ...known,
      status: "pending",
      rawTag: "other:待指定",
      target: null,
      namespace: null,
    },
    { ...known, status: "mapped", rawTag: "other:只设规则", target: null },
  ];
  const read = vi
    .spyOn(commands, "localVocabulary")
    .mockResolvedValue({ revision: 1, cancellableBatchIds: [], rows: words });
  vi.spyOn(commands, "tagAliasesList").mockResolvedValue([
    { ...alias, id: 999, pattern: "前缀旅游" },
    alias,
    { id: 9, namespace: null, name: null, pattern: "不采用" },
  ]);
  const load = vi
    .spyOn(commands, "tagsCandidates")
    .mockImplementation(async ({ query }) => {
      const candidates: TagCandidate[] = [author, content].map((tag) => ({
        usage: {
          tag,
          works: tag.workCount,
          aliases: tag === content ? [alias] : [],
          otherNames: tag === content ? ["旅游"] : [],
          ipNames: null,
          aliasOf: null,
        },
        selection: {
          tagId: tag.id,
          name: tag.name,
          namespace: tag.namespace,
          token: String(tag.id),
        },
        rawTags:
          tag === content
            ? [
                "other:出行",
                "other:足迹",
                "parody:同名",
                "ip:同名",
                "parody:其他",
              ]
            : [],
        matchedName: false,
        matchedExactName: false,
        matchedAliases: query === "旅游" ? ["旅游"] : [],
        matchedRawTags:
          query === "出行" || query === "出门" ? ["other:出行"] : [],
        matchedTranslations: query === "出门" ? ["出门"] : [],
      }));
      return { items: query ? candidates.slice(1) : candidates, next: null };
    });
  const invoke = mount();
  click("Tag 管理");
  fireEvent.click(screen.getByRole("button", { name: /^待确认/ }));
  expect(load).not.toHaveBeenCalled();
  click("词库与规则");
  const table = within(await screen.findByRole("table", { name: "已有 Tag" }));
  expect(table.getAllByRole("row")).toHaveLength(3);
  expect(button("作者：旅行 的写法").closest("tr")?.textContent).toContain(
    "7 部",
  );
  expect(button("内容：旅行 的写法").closest("tr")?.textContent).toContain(
    "0 部",
  );
  expect(read).not.toHaveBeenCalled();
  const search = screen.getByLabelText("搜索 Tag");
  for (const [query, match] of [
    ["旅游", "匹配模糊关键词"],
    ["出行", "匹配原词"],
    ["出门", "匹配原词"],
  ]) {
    fireEvent.change(search, { target: { value: query } });
    const hint = await screen.findByText(new RegExp(match));
    const toggle = button("内容：旅行 的写法");
    expect(toggle.contains(hint)).toBe(false);
    expect(toggle.querySelector("small")?.textContent).toBe(
      "出行 | 足迹 | 同名 | 其他 | 旅游",
    );
    expect(load).toHaveBeenLastCalledWith({
      namespace: null,
      query,
      cursor: null,
      limit: 50,
    });
    expect(
      screen.queryByRole("button", { name: "作者：旅行 的写法" }),
    ).toBeNull();
  }
  click("内容：旅行 的写法");
  await find("other:出行");
  const source = (word: string) =>
    button(word).closest(".tag-source")?.querySelector("small")?.textContent;
  expect(source("ip:同名")).toBe("ip");
  expect(source("parody:同名")).toBe("parody");
  expect(source("parody:其他")).toBe("parody");
  expect(screen.getAllByText("parody")).toHaveLength(1);
  expect(button("other:足迹 · 已屏蔽")).toBeTruthy();
  expect(screen.queryByText(/作品显示/)).toBeNull();
  expect(screen.getByText("次级 Tag")).toBeTruthy();
  expect(screen.getByText("模糊关键词")).toBeTruthy();
  expect(screen.getByText("出门")).toBeTruthy();
  expect(screen.queryByText(/远方|待指定|只设规则/)).toBeNull();
  click("旅游");
  await find("修改模糊关键词 旅游");
  expect(
    screen.queryByRole("button", { name: "修改模糊关键词 前缀旅游" }),
  ).toBeNull();
  expect(screen.getByLabelText("查找模糊关键词或目标")).toHaveProperty(
    "value",
    "旅游",
  );
  fireEvent.change(screen.getByLabelText("查找模糊关键词或目标"), {
    target: { value: "忽略" },
  });
  expect(button("修改模糊关键词 不采用")).toBeTruthy();
  const similar = Array.from({ length: 65 }, (_, i) => ({
    ...known,
    rawTag: "other:出行" + i,
    workCount: 888,
    target: author,
    namespace: author.namespace,
  }));
  read.mockResolvedValue({
    revision: 2,
    cancellableBatchIds: [],
    rows: [...similar, ...words],
  });
  click("已有 Tag");
  fireEvent.click(await find("other:出行"));
  await find("修改次级 Tag other:出行");
  expect(screen.getByLabelText("查找原名称或显示名称")).toHaveProperty(
    "value",
    "other:出行",
  );
  fireEvent.change(screen.getByLabelText("查找原名称或显示名称"), {
    target: { value: "" },
  });
  expect(button("修改次级 Tag other:出行0")).toBeTruthy();
  click("加载更多");
  expect(button("修改次级 Tag other:远方")).toBeTruthy();
  expect(button("修改次级 Tag other:待指定")).toBeTruthy();
  expect(button("修改次级 Tag other:只设规则")).toBeTruthy();
  expect(button("取消屏蔽 other:足迹")).toBeTruthy();
  expect(
    invoke.mock.calls.filter(([name]) =>
      [
        "tags_change",
        "local_mapping_save",
        "tag_aliases_upsert",
        "tags_delete",
      ].includes(name),
    ),
  ).toHaveLength(0);
});

test("旧分页游标拒绝后从头重读，快速改词丢弃迟到结果", async () => {
  const paging = commands.tagsCandidates;
  const first = deferred<Awaited<ReturnType<typeof paging>>>();
  const read = vi
    .spyOn(commands, "tagsCandidates")
    .mockImplementationOnce(async (args) => ({
      ...(await paging(args)),
      next: 44,
    }))
    .mockRejectedValueOnce(conflict);
  mount();
  click("Tag 管理");
  click("词库与规则");
  fireEvent.click(await find("加载更多"));
  await screen.findByText(/无法继续读取标签/);
  click("重试");
  await waitFor(() => expect(read).toHaveBeenCalledTimes(3));
  expect(read.mock.calls.map(([args]) => args.cursor)).toEqual([
    null,
    44,
    null,
  ]);
  const field = screen.getByLabelText("搜索 Tag");
  read.mockReturnValueOnce(first.promise);
  fireEvent.change(field, { target: { value: "作者" } });
  await waitFor(() => expect(read).toHaveBeenCalledTimes(4));
  fireEvent.change(field, { target: { value: "待读" } });
  await find("个人：待读 的写法");
  await act(async () =>
    first.resolve(
      await paging({ query: "作者", namespace: null, cursor: null, limit: 50 }),
    ),
  );
  expect(
    screen.queryByRole("button", { name: "作者：示例作者 的写法" }),
  ).toBeNull();
});

test("删除响应不明时不重放、不恢复目标，保留其他条件并提示复核", async () => {
  start();
  const submit = vi
    .spyOn(commands, "tagsDelete")
    .mockRejectedValueOnce({ ...conflict, code: "timeout" });
  await show();
  await check();
  click(action);
  await screen.findByText(/未能确认删除结果/);
  expect(submit).toHaveBeenCalledTimes(1);
  clean();
});

test("预检前后同点连击、按住取消后移至确认和重复回车均不提交", async () => {
  start();
  const submit = vi.spyOn(commands, "tagsDelete");
  await show();
  const point = { clientX: 320, clientY: 35, detail: 1 };
  const target = button(remove);
  fireEvent.mouseDown(target, point);
  fireEvent.mouseUp(target, point);
  fireEvent.click(target, point);
  const confirm = await find(action);
  fireEvent.mouseDown(confirm, point);
  fireEvent.mouseUp(confirm, point);
  expect(fireEvent.click(confirm, point)).toBe(false);
  expect(fireEvent.keyDown(confirm, { key: "Enter", repeat: true })).toBe(
    false,
  );
  fireEvent.mouseDown(button("取消"), { ...point, clientX: 380 });
  fireEvent.mouseUp(confirm, { ...point, clientX: 450 });
  expect(fireEvent.click(confirm, { ...point, clientX: 450 })).toBe(false);
  expect(submit).not.toHaveBeenCalled();
  expect(readQuery().excludeTags).toEqual([4]);
  expect(readLabels()).toContainEqual(retired);
});

test.each([
  [
    "标签或名称对照已变化，请刷新后重新选择",
    "标签或名称规则已变化，请刷新后重新选择",
  ],
  [
    "标签或名称对照已变化，请刷新后重新选择（附注）",
    "标签或名称对照已变化，请刷新后重新选择（附注）",
  ],
  ["原词对照仍引用这个标签", "次级 Tag 仍引用这个标签"],
  [
    "别名、原词对照或原词偏好仍引用这个标签",
    "模糊关键词、次级 Tag 或原词偏好仍引用这个标签",
  ],
  ["个人输入「原词对照与别名」", "个人输入「原词对照与别名」"],
])("删除冲突只翻译宿主整条固定提示 %s", async (detail, expected) => {
  start();
  vi.spyOn(commands, "tagsDeletePreview").mockRejectedValueOnce({
    ...conflict,
    detail: "关联记录冲突：" + detail,
  });
  await show();
  click(remove);
  expect((await screen.findByRole("alert")).textContent).toBe(
    "未删除。" + expected,
  );
  expect(readLabels()).toContainEqual(retired);
});

test("提交期间离开，拒绝原因仍能看到，不能用旧快照覆盖更新的持久选择", async () => {
  start();
  const response = deferred<null>();
  vi.spyOn(commands, "tagsDelete").mockReturnValueOnce(response.promise);
  await show();
  await check();
  click(action);
  clean();
  click("自动打 Tag");
  const next = { ...readQuery(), text: "后续改词" };
  localStorage.setItem(queryKey, JSON.stringify(next));
  await act(async () => response.reject(conflict));
  await screen.findByText(/未删除.*仍有手动否决记录/);
  expect(readQuery()).toEqual(next);
  expect(readLabels()).toEqual([other]);
});

test.each([1, 2, 3, 4, 5, 6])(
  "严格读取两项，原值或暂存的第 %i 次读取抛错均不得删除",
  async (nth) => {
    start();
    const submit = vi.spyOn(commands, "tagsDelete");
    await show();
    await check();
    const read = localStorage.getItem.bind(localStorage);
    const previous = [read(queryKey), read(labelKey)];
    let count = 0;
    vi.spyOn(localStorage, "getItem").mockImplementation((k: string) => {
      if ((k === queryKey || k === labelKey) && ++count === nth)
        throw new Error("unavailable");
      return read(k);
    });
    click(action);
    await screen.findByText(/未发送删除请求/);
    expect(submit).not.toHaveBeenCalled();
    expect([read(queryKey), read(labelKey)]).toEqual(previous);
  },
);

test.each(["mixed", "memory"])(
  "原查询与标签未完整落盘时不以兜底值覆盖 %s",
  async (mode) => {
    start();
    const submit = vi.spyOn(commands, "tagsDelete");
    await show();
    await check();
    if (mode === "mixed")
      localStorage.setItem(labelKey, JSON.stringify([other]));
    else {
      const save = vi
        .spyOn(localStorage, "setItem")
        .mockImplementationOnce(() => {
          throw new Error("no space");
        });
      writeLibraryQuery({ ...defaultLibraryQuery, text: "内存改词" }, []);
      save.mockRestore();
    }
    try {
      const previous = [readQuery(), readLabels()];
      click(action);
      await screen.findByText(/未发送删除请求/);
      expect(submit).not.toHaveBeenCalled();
      expect([readQuery(), readLabels()]).toEqual(previous);
    } finally {
      if (mode === "memory") writeLibraryQuery(defaultLibraryQuery, []);
    }
  },
);

test.each(["staging", "restoreQuery", "restoreLabels"])(
  "复原失败提示核对，保留无关条件 %s",
  async (mode) => {
    start();
    const submit = vi
      .spyOn(commands, "tagsDelete")
      .mockRejectedValueOnce(conflict);
    await show();
    await check();
    const save = localStorage.setItem.bind(localStorage);
    let count = 0;
    vi.spyOn(localStorage, "setItem").mockImplementation(
      (k: string, v: string) => {
        if (k === queryKey || k === labelKey) {
          count++;
          const fail =
            mode === "staging" ? [2, 3] : mode === "restoreQuery" ? [3] : [4];
          if (fail.includes(count)) throw new Error("no space");
        }
        save(k, v);
      },
    );
    click(action);
    await screen.findByText(/原筛选可能未完全恢复/);
    expect(submit).toHaveBeenCalledTimes(mode === "staging" ? 0 : 1);
    expect(readQuery()).toMatchObject({
      text: "原文",
      formats: ["cbz"],
      includeTags: [1],
    });
    expect(readLabels()).toContainEqual(other);
  },
);

const resetLibrary = () =>
  emitMockEvent(EVENTS.libraryChanged, {
    added: [],
    removed: [],
    updated: [],
    reset: true,
  });

test.each(["success", "failure"])(
  "通知重绘后仍受保护，冻结后等待本库恢复再处理 %s",
  async (mode) => {
    start();
    const response = deferred<null>();
    vi.spyOn(commands, "tagsDelete").mockReturnValueOnce(response.promise);
    await show();
    await check();
    click(action);
    await act(async () => resetLibrary());
    await find("作者：示例作者 的写法");
    click("资料库");
    fireEvent.mouseDown(window, { button: 3 });
    expect(button("取消")).toHaveProperty("disabled", true);
    expect(screen.queryByRole("combobox", { name: "搜索作品" })).toBeNull();
    const thaw = freezeDesktop();
    try {
      await act(async () =>
        mode === "success" ? response.resolve(null) : response.reject(conflict),
      );
      expect(button("取消")).toHaveProperty("disabled", true);
      clean();
    } finally {
      await act(async () => thaw());
    }
    if (mode === "success") {
      await screen.findByText(/已删除正式标签/);
      clean();
    } else {
      await screen.findByText(/仍有手动否决记录/);
      expect(readQuery().excludeTags).toEqual([4]);
      expect(readLabels()).toContainEqual(retired);
    }
  },
);

test.each(["success", "reject"])(
  "无通知且不结算，超时可操作，暂缓同词并保留同号新选择及其历史，迟到 %s",
  async (mode) => {
    start();
    const response = deferred<null>();
    const submit = vi
      .spyOn(commands, "tagsDelete")
      .mockReturnValueOnce(response.promise);
    await show();
    await check();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    click(action);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(29999);
    });
    expect(button("取消")).toHaveProperty("disabled", true);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    vi.useRealTimers();
    await screen.findByText(/未能确认删除结果/);
    clean();
    click("资料库");
    const field = await screen.findByRole("combobox", { name: "搜索作品" });
    async function choose(name: string) {
      fireEvent.focus(field);
      fireEvent.click(field);
      fireEvent.change(field, { target: { value: "原文 个人：" + name } });
      fireEvent.click(await find("包含 个人：" + name));
    }
    await choose("读完");
    await screen.findByText(/暂时不能用于筛选/);
    clean();
    const fresh = { ...retired, name: "同号新词" };
    vi.spyOn(commands, "searchAssist").mockResolvedValue({
      suggestions: [{ tag: fresh, matchedAlias: null, workCount: 0 }],
      related: [],
    });
    await choose("同号新词");
    await find("移除条件 包含 个人：同号新词");
    click("Tag 管理");
    await act(async () =>
      mode === "success" ? response.resolve(null) : response.reject(conflict),
    );
    await act(async () => resetLibrary());
    fireEvent.mouseDown(window, { button: 3 });
    await find("移除条件 包含 个人：同号新词");
    expect(readLabels()).toContainEqual(fresh);
    expect(readQuery().includeTags).toEqual([1, 4]);
    expect(submit).toHaveBeenCalledTimes(1);
  },
);

test("当前筛选没有目标时不暂存，外部持久条件变化则拒发", async () => {
  const query = {
    ...defaultLibraryQuery,
    includeTags: [other.id],
    text: "独立搜索",
    ratingMin: 3,
  };
  writeLibraryQuery(query, [other]);
  mount();
  const submit = vi
    .spyOn(commands, "tagsDelete")
    .mockRejectedValueOnce(conflict);
  await show();
  await check();
  const save = vi.spyOn(localStorage, "setItem");
  click(action);
  await screen.findByText(/仍有手动否决记录/);
  expect(
    save.mock.calls.filter(([k]) => k === queryKey || k === labelKey),
  ).toEqual([]);
  click("关闭");
  await check();
  const newer = { ...readQuery(), text: "新决定" };
  localStorage.setItem(queryKey, JSON.stringify(newer));
  click(action);
  await screen.findByText(/未发送删除请求/);
  expect(readQuery()).toEqual(newer);
  expect(submit).toHaveBeenCalledTimes(1);
});

test("重开后旧文档迟到拒绝不会向新文档恢复筛选", async () => {
  start();
  const response = deferred<null>();
  vi.spyOn(commands, "tagsDelete").mockReturnValueOnce(response.promise);
  await show();
  await check();
  click(action);
  clean();
  cleanup();
  render(<App />);
  click("资料库");
  await find("移除条件 包含 作者：示例作者");
  await act(async () => response.reject(conflict));
  expect(screen.queryByText(/仍有手动否决记录/)).toBeNull();
  clean();
});

test("IP 列表与新增目标按英文标题显示，确认、定位与保存仍核对原名及编号", async () => {
  const save = vi.spyOn(commands, "localMappingSave");
  const ip = {
    ...other,
    id: 733,
    namespace: "ip" as const,
    name: "state of play",
  };
  vi.spyOn(commands, "tagsCandidates").mockResolvedValue({
    items: [
      {
        usage: {
          tag: ip,
          works: 1,
          aliases: [],
          otherNames: [],
          ipNames: null,
          aliasOf: null,
        },
        rawTags: [],
        matchedName: false,
        matchedExactName: false,
        matchedAliases: [],
        matchedRawTags: [],
        matchedTranslations: [],
        selection: {
          tagId: ip.id,
          name: ip.name,
          namespace: ip.namespace,
          token: "offline-ip",
        },
      },
    ],
    next: null,
  });
  const read = vi.spyOn(commands, "tagsList");
  read.mockResolvedValue([ip]);
  mount();
  click("Tag 管理");
  click("词库与规则");
  const expand = await find("IP：State of Play 的写法");
  fireEvent.click(expand);
  const add = await find("增加次级 Tag IP · State of Play");
  fireEvent.click(add);
  const editor = within(screen.getByRole("dialog", { name: "增加次级 Tag" }));
  expect(editor.getByText("IP · State of Play")).toBeTruthy();
  expect(editor.queryByRole("combobox")).toBeNull();
  const field = editor.getByLabelText("原词");
  fireEvent.change(field, { target: { value: "parody:synthetic-case" } });
  fireEvent.keyDown(field, { key: "Enter" });
  expect(save).not.toHaveBeenCalled();
  fireEvent.click(editor.getByRole("button", { name: "保存次级 Tag" }));
  expect(
    screen.getByRole("dialog", { name: "保存次级 Tag" }).textContent,
  ).toContain("IP · state of play");
  fireEvent.click(
    within(screen.getByRole("dialog", { name: "保存次级 Tag" })).getByRole(
      "button",
      { name: "取消" },
    ),
  );
  expect(save).not.toHaveBeenCalled();
  fireEvent.click(editor.getByRole("button", { name: "保存次级 Tag" }));
  read.mockResolvedValueOnce([{ ...ip, id: 888 }]);
  click("确认保存次级 Tag");
  await screen.findByText(/目标标签已变化/);
  expect(save).not.toHaveBeenCalled();
  fireEvent.click(editor.getByRole("button", { name: "保存次级 Tag" }));
  click("确认保存次级 Tag");
  await waitFor(() => expect(save).toHaveBeenCalledOnce());
  expect(save.mock.calls[0][0]).toMatchObject({
    changes: [
      {
        rawTag: "parody:synthetic-case",
        namespace: "ip",
        name: "state of play",
        action: "map",
      },
    ],
  });
  expect(read).toHaveBeenCalledWith({
    namespace: "ip",
    prefix: "state of play",
    limit: 1,
  });
});

test("展开当前标签添加对照，锁定分类，读回快照前不写，确认时核对目标身份", async () => {
  const save = vi.spyOn(commands, "localMappingSave");
  const original = commands.tagsList;
  const read = vi.spyOn(commands, "tagsList");
  mount();
  click("Tag 管理");
  click("词库与规则");
  const expand = await find("作者：示例作者 的写法");
  fireEvent.click(expand);
  const add = await find("增加次级 Tag 作者 · 示例作者");
  fireEvent.click(add);
  const editor = within(screen.getByRole("dialog", { name: "增加次级 Tag" }));
  expect(editor.getByText("作者 · 示例作者")).toBeTruthy();
  expect(editor.queryByRole("combobox")).toBeNull();
  const field = editor.getByLabelText("原词");
  fireEvent.change(field, { target: { value: "artist:sample-first" } });
  fireEvent.keyDown(field, { key: "Enter" });
  expect(save).not.toHaveBeenCalled();
  fireEvent.click(editor.getByRole("button", { name: "保存次级 Tag" }));
  expect(
    screen.getByRole("dialog", { name: "保存次级 Tag" }).textContent,
  ).toContain("作者 · 示例作者");
  fireEvent.click(
    within(screen.getByRole("dialog", { name: "保存次级 Tag" })).getByRole(
      "button",
      { name: "取消" },
    ),
  );
  expect(save).not.toHaveBeenCalled();
  fireEvent.click(editor.getByRole("button", { name: "保存次级 Tag" }));
  read.mockImplementationOnce(async (args) =>
    (await original(args)).map((t) => ({ ...t, id: 888 })),
  );
  click("确认保存次级 Tag");
  await screen.findByText(/目标标签已变化/);
  expect(save).not.toHaveBeenCalled();
  fireEvent.click(editor.getByRole("button", { name: "保存次级 Tag" }));
  click("确认保存次级 Tag");
  await waitFor(() => expect(save).toHaveBeenCalledOnce());
  expect(save.mock.calls[0][0]).toMatchObject({
    changes: [
      {
        rawTag: "artist:sample-first",
        namespace: "author",
        name: "示例作者",
        action: "map",
      },
    ],
  });
  expect(read).toHaveBeenCalledWith({
    namespace: "author",
    prefix: "示例作者",
    limit: 1,
  });
});

test("原词被拒后按当前标签恢复原输入，使用新快照再次核对并单独确认，取消后不重放", async () => {
  mount();
  const save = vi
    .spyOn(commands, "localMappingSave")
    .mockRejectedValueOnce(conflict);
  const status = await commands.localImportStatus();
  const snapshot = await commands.localVocabulary({
    libraryUid: status.libraryUid,
  });
  const read = vi
    .spyOn(commands, "localVocabulary")
    .mockResolvedValueOnce(snapshot)
    .mockResolvedValue({
      ...snapshot,
      revision: snapshot.revision + 1,
      cancellableBatchIds: [432],
    });
  const target = vi.spyOn(commands, "tagsList");
  click("Tag 管理");
  click("词库与规则");
  fireEvent.click(await find("作者：示例作者 的写法"));
  const add = "增加次级 Tag 作者 · 示例作者";
  fireEvent.click(await find(add));
  const editor = async () =>
    within(await screen.findByRole("dialog", { name: "增加次级 Tag" }));
  const original = await editor();
  const raw = "artist:study-x";
  fireEvent.change(original.getByLabelText("原词"), { target: { value: raw } });
  fireEvent.click(original.getByRole("button", { name: "保存次级 Tag" }));
  click("确认保存次级 Tag");
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  const opened = await editor();
  expect(opened.getByLabelText("原词")).toHaveProperty("value", raw);
  expect(screen.queryByRole("dialog", { name: "保存次级 Tag" })).toBeNull();
  expect(save).toHaveBeenCalledOnce();
  const checks = target.mock.calls.length;
  fireEvent.click(opened.getByRole("button", { name: "保存次级 Tag" }));
  expect(
    screen.getByRole("dialog", { name: "保存次级 Tag" }).textContent,
  ).toContain("432");
  expect(save).toHaveBeenCalledOnce();
  click("确认保存次级 Tag");
  await waitFor(() => expect(save).toHaveBeenCalledTimes(2));
  expect(target.mock.calls.length).toBeGreaterThan(checks);
  expect(save.mock.calls[1][0]).toMatchObject({
    revision: snapshot.revision + 1,
    cancelBatchIds: [432],
    changes: save.mock.calls[0][0].changes,
  });
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "增加次级 Tag" })).toBeNull(),
  );
  fireEvent.click(await find(add));
  const next = await editor();
  expect(next.getByLabelText("原词")).toHaveProperty("value", "");
  fireEvent.change(next.getByLabelText("原词"), {
    target: { value: "artist:cancel" },
  });
  fireEvent.click(next.getByRole("button", { name: "取消" }));
  click(add);
  expect((await editor()).getByLabelText("原词")).toHaveProperty("value", "");
  expect(save).toHaveBeenCalledTimes(2);
});

test("保存被拒后次级 Tag 表连续读取失败，可直接重试，读回只恢复原词，取消后清空", async () => {
  mount();
  const save = vi
    .spyOn(commands, "localMappingSave")
    .mockRejectedValueOnce(conflict);
  click("Tag 管理");
  click("词库与规则");
  fireEvent.click(await find("作者：示例作者 的写法"));
  const add = "增加次级 Tag 作者 · 示例作者";
  fireEvent.click(await find(add));
  const raw = "artist:retry";
  fireEvent.change(screen.getByLabelText("原词"), { target: { value: raw } });
  const read = vi
    .spyOn(commands, "localVocabulary")
    .mockRejectedValueOnce(conflict)
    .mockRejectedValueOnce(conflict);
  click("保存次级 Tag");
  click("确认保存次级 Tag");

  for (const attempt of [1, 2]) {
    await waitFor(() => expect(read).toHaveBeenCalledTimes(attempt));
    const retry = await find("重试读取次级 Tag 表");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(button(add)).toHaveProperty("disabled", true);
    expect(save).toHaveBeenCalledOnce();
    fireEvent.click(retry);
  }
  const editor = await screen.findByRole("dialog", { name: "增加次级 Tag" });
  expect(within(editor).getByLabelText("原词")).toHaveProperty("value", raw);
  expect(screen.queryByRole("dialog", { name: "保存次级 Tag" })).toBeNull();
  expect(read).toHaveBeenCalledTimes(3);
  fireEvent.click(within(editor).getByRole("button", { name: "取消" }));
  click(add);
  expect(screen.getByLabelText("原词")).toHaveProperty("value", "");
  expect(save).toHaveBeenCalledOnce();
});

test.each(["资料库", "同名编号"] as const)(
  "写入迟到被拒后已换%s，不向同名项交接草稿或确认",
  async (different) => {
    mount();
    const status = await commands.localImportStatus();
    const vocabulary = await commands.localVocabulary({
      libraryUid: status.libraryUid,
    });
    const calls = vi.spyOn(commands, "tagsCandidates");
    const pending =
      deferred<Awaited<ReturnType<typeof commands.localMappingSave>>>();
    const save = vi
      .spyOn(commands, "localMappingSave")
      .mockReturnValueOnce(pending.promise);
    click("Tag 管理");
    click("词库与规则");
    const name = "作者：示例作者 的写法";
    const add = "增加次级 Tag 作者 · 示例作者";
    fireEvent.click(await find(name));
    fireEvent.click(await find(add));
    fireEvent.change(screen.getByLabelText("原词"), {
      target: { value: "artist:for-first-only" },
    });
    click("保存次级 Tag");
    click("确认保存次级 Tag");
    await waitFor(() => expect(save).toHaveBeenCalledOnce());
    const first = await calls.mock.results[0].value;
    vi.spyOn(commands, "localVocabulary").mockResolvedValue(vocabulary);
    if (different === "资料库") {
      vi.spyOn(commands, "localImportStatus").mockResolvedValue({
        ...status,
        libraryUid: "another-library",
      });
    } else {
      calls.mockResolvedValue({
        ...first,
        items: first.items.map((item: TagCandidate) => ({
          ...item,
          usage: {
            ...item.usage,
            tag: { ...item.usage.tag, id: item.usage.tag.id + 700 },
          },
          selection: { ...item.selection, tagId: item.selection.tagId + 700 },
        })),
      });
    }
    await act(async () => pending.reject(conflict));
    const updated = await find(name);
    if (updated.getAttribute("aria-expanded") === "false")
      fireEvent.click(updated);
    fireEvent.click(await find(add));
    expect(screen.getByLabelText("原词")).toHaveProperty("value", "");
    expect(screen.queryByRole("dialog", { name: "保存次级 Tag" })).toBeNull();
    expect(save).toHaveBeenCalledOnce();
  },
);
