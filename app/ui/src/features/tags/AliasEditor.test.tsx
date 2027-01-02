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
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../../App";
import { useTagChange } from "./useTagChange";
import type {
  TagAliasDto,
  TagDto,
  TagsListArgs,
  TagsChangeArgs,
  TagsUsageArgs,
  TagUsageDto,
} from "../../ipc";
import { createLibraryMock } from "../../mocks/libraryMock";
import { sampleLibrary, samplePrefix } from "../../mocks/desktop";

let lifetime: AbortController;
type Mock = ReturnType<typeof createLibraryMock>;
const travel = {
  id: 71,
  name: "旅行",
  namespace: "content",
  workCount: 2,
} satisfies TagDto;
const author = { ...travel, id: 72, namespace: "author" } satisfies TagDto;
const offline = {
  code: "io",
  message: "合成断开",
  detail: null,
  retryable: true,
};
const usage = (tag: TagDto, otherNames: string[] = []): TagUsageDto => ({
  tag,
  works: tag.workCount,
  aliasOf: null,
  aliases: [],
  ipNames: null,
  otherNames,
});

function start(wrap: (mock: Mock) => Mock = (mock) => mock) {
  lifetime = new AbortController();
  const invoke = vi.fn(wrap(createLibraryMock(3, lifetime.signal)));
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  click("Tag 管理");
  return (cmd: string) =>
    invoke.mock.calls
      .filter(([name]) => name === cmd)
      .map(([, payload]) => payload);
}

afterEach(() => {
  cleanup();
  lifetime.abort();
  clearMocks();
  localStorage.clear();
});

function dialog(name = "增加模糊关键词") {
  return within(screen.getByRole("dialog", { name }));
}
function click(name: string, root: ReturnType<typeof within> = screen) {
  fireEvent.click(root.getByRole("button", { name }));
}
function enter(field: HTMLElement, value: string) {
  fireEvent.change(field, { target: { value } });
}
function aliases() {
  click("词库与规则");
  click("更多规则");
  click("模糊关键词");
}
function add() {
  aliases();
  click("增加模糊关键词");
  return dialog();
}

test("按分类翻页找到同名正式标签，迟到搜索与模糊关键词组都不代选，重复提交仅写入一次", async () => {
  let release!: (result: unknown) => void;
  let finish!: () => void;
  let retry = true;
  const calls = start((mock) => async (cmd, payload) => {
    if (cmd === "tags_usage") {
      const { args } = payload as { args: TagsUsageArgs };
      if (args.query === "早")
        return new Promise((resolve) => {
          release = resolve;
        });
      if (args.namespace === "content" && args.cursor === 97) {
        if (retry) {
          retry = false;
          throw offline;
        }
        return { items: [usage(travel)], next: null };
      }
      if (args.namespace === "content")
        return {
          items: [usage({ ...travel, id: 73, name: "远足" }, ["旅行"])],
          next: 97,
        };
      return { items: [usage(author)], next: null };
    }
    if (cmd === "tags_list") return [travel];
    if (cmd === "tag_aliases_upsert")
      await new Promise<void>((resolve) => {
        finish = resolve;
      });
    return mock(cmd, payload);
  });
  const form = add();
  const search = form.getByRole("searchbox");
  await form.findByRole("button", { name: "选择 旅行 · 作者" });
  enter(search, "早");
  await waitFor(() => expect(release).toBeTypeOf("function"));
  enter(search, "旅行");
  enter(form.getByRole("combobox", { name: "分类" }), "content");
  const first = await form.findByRole("button", { name: "选择 远足 · 内容" });
  release({ items: [usage(author)], next: null });
  fireEvent.keyDown(search, { key: "Enter" });
  expect(form.getByRole("button", { name: "保存" })).toHaveProperty(
    "disabled",
    true,
  );
  fireEvent.keyDown(search, { key: "ArrowDown" });
  expect(document.activeElement).toBe(first);
  fireEvent.keyDown(first, { key: "ArrowUp" });
  expect(document.activeElement).toBe(search);
  form.getByRole("button", { name: "加载更多" }).focus();
  click("加载更多", form);
  await form.findByText("读取标签失败");
  expect(document.activeElement).toBe(
    form.getByRole("button", { name: "重试" }),
  );
  click("重试", form);
  const next = await form.findByRole("button", { name: "选择 旅行 · 内容" });
  expect(document.activeElement).toBe(next);
  expect(form.queryByRole("button", { name: "选择 旅行 · 作者" })).toBeNull();
  expect(calls("tags_usage").slice(-2)).toEqual(
    Array(2).fill({
      args: { namespace: "content", query: "旅行", cursor: 97, limit: 50 },
    }),
  );
  click("选择 旅行 · 内容", form);
  const pattern = form.getByLabelText("模糊关键词（原写法）");
  expect(document.activeElement).toBe(pattern);
  enter(pattern, "漫游");
  expect(
    form.getByText("搜索包含模糊关键词时，搜「漫游」也能找到「旅行」。"),
  ).toBeTruthy();
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
  expect(form.getByText(/也会影响本库的标签建议和导入/)).toBeTruthy();
  click("保存", form);
  fireEvent.submit(pattern.closest("form")!);
  await waitFor(() => expect(finish).toBeTypeOf("function"));
  expect(calls("tag_aliases_upsert")).toEqual([
    { args: { id: null, pattern: "漫游", namespace: "content", name: "旅行" } },
  ]);
  expect(form.getByRole("button", { name: "取消" })).toHaveProperty(
    "disabled",
    true,
  );
  finish();
  expect(
    (
      await screen.findByRole("button", { name: "修改模糊关键词 漫游" })
    ).closest("tr")?.textContent,
  ).toContain("内容漫游→旅行");
  expect(calls("tags_change")).toHaveLength(0);
});

test("已有 Tag 快捷添加，取消更换保留初值，标签替换、断开和换目标均不污染原页", async () => {
  let phase = 0;
  const calls = start((mock) => async (cmd, payload) => {
    if (
      cmd === "tags_list" &&
      (payload as { args: TagsListArgs }).args.prefix !== "漫游"
    ) {
      if (++phase === 1)
        return [{ id: 90, name: "示例原作", namespace: "ip", workCount: 0 }];
      if (phase === 2) throw offline;
    }
    return mock(cmd, payload);
  });
  click("词库与规则");
  const namespace = screen.getByRole("combobox", { name: "命名空间" });
  const query = screen.getByRole("searchbox", { name: "搜索 Tag" });
  enter(namespace, "ip");
  enter(query, "示例原作");
  fireEvent.click(
    await screen.findByRole("button", { name: /^IP：示例原作 的写法$/ }),
  );
  fireEvent.click(
    await screen.findByRole("button", { name: "增加模糊关键词 示例原作" }),
  );
  const form = dialog();
  const pattern = form.getByLabelText("模糊关键词（原写法）");
  enter(pattern, "漫游");
  click("更换", form);
  const lookup = dialog("查找已有标签");
  expect(lookup.getByRole("searchbox")).toHaveProperty("value", "");
  expect(lookup.getByRole("combobox")).toHaveProperty("value", "");
  enter(lookup.getByRole("searchbox"), "无匹配");
  await lookup.findByText("没有符合条件的 Tag");
  click("取消", lookup);
  expect(pattern).toHaveProperty("value", "漫游");
  click("保存", form);
  click("确认保存", dialog("核对模糊关键词规则"));
  await form.findByText(/目标标签已变化/);
  click("更换", form);
  fireEvent.click(
    await dialog("查找已有标签").findByRole("button", {
      name: "选择 示例作者 · 作者",
    }),
  );
  click("保存", form);
  click("确认保存", dialog("核对模糊关键词规则"));
  await screen.findByText("合成断开");
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
  expect(pattern).toHaveProperty("value", "漫游");
  click("保存", form);
  click("确认保存", dialog("核对模糊关键词规则"));
  await screen.findByText("已排队重新识别 Tag");
  expect(calls("tag_aliases_upsert")).toEqual([
    {
      args: {
        id: null,
        pattern: "漫游",
        namespace: "author",
        name: "示例作者",
      },
    },
  ]);
  expect(namespace).toHaveProperty("value", "ip");
  expect(query).toHaveProperty("value", "示例原作");
  expect(calls("tags_candidates").at(-1)).toEqual({
    args: { namespace: "ip", query: "示例原作", cursor: null, limit: 50 },
  });
});

test("手动指定填反时从原写法找正式标签，显式纠正可恢复，两处都不猜分类", async () => {
  const calls = start((mock) => (cmd, payload) => {
    if (cmd === "tags_usage")
      return { items: [usage(author), usage(travel)], next: null };
    if (cmd === "tags_list") return [travel];
    return mock(cmd, payload);
  });
  const form = add();
  fireEvent.click(form.getByLabelText("手动指定"));
  const pattern = form.getByLabelText("模糊关键词（原写法）");
  enter(pattern, "旅行");
  enter(form.getByLabelText("目标标签"), "漫游");
  expect(form.getByText("请选择目标分类")).toBeTruthy();
  async function correct() {
    click("找已有标签", form);
    const lookup = dialog("查找已有标签");
    expect(lookup.getByRole("searchbox")).toHaveProperty("value", "旅行");
    fireEvent.click(
      await lookup.findByRole("button", {
        name: "给它增加模糊关键词 旅行 · 内容",
      }),
    );
    expect(pattern).toHaveProperty("value", "漫游");
    expect(form.getByRole("group", { name: "旅行 · 内容" })).toBeTruthy();
  }
  await correct();
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
  click("恢复原输入", form);
  expect(pattern).toHaveProperty("value", "旅行");
  expect(form.getByLabelText("目标标签")).toHaveProperty("value", "漫游");
  expect(form.getByLabelText("目标分类")).toHaveProperty("value", "");
  enter(form.getByLabelText("目标分类"), "content");
  click("保存", form);
  expect((await form.findByRole("alert")).textContent).toContain(
    "已是「内容」分类的正式名称",
  );
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
  await correct();
  click("保存", form);
  await screen.findByText("已排队重新识别 Tag");
  expect(calls("tag_aliases_upsert").at(-1)).toEqual({
    args: { id: null, pattern: "漫游", namespace: "content", name: "旅行" },
  });
  expect(calls("tags_change")).toHaveLength(0);
});

test("从原写法转到正式改名，即使没有冲突也要确认，取消保留输入，确认只提交原令牌", async () => {
  const calls = start();
  const form = add();
  fireEvent.click(form.getByLabelText("手动指定"));
  const pattern = form.getByLabelText("模糊关键词（原写法）");
  enter(pattern, "示例原作");
  enter(form.getByLabelText("目标标签"), "新原作");
  async function preview() {
    click("找已有标签", dialog());
    fireEvent.click(
      await dialog("查找已有标签").findByRole("button", {
        name: "改名 示例原作 · IP",
      }),
    );
    const editor = dialog("修改标签名称");
    expect(editor.getByLabelText("新显示名")).toHaveProperty("value", "新原作");
    const button = editor.getByRole("button", { name: "查看改名影响" });
    await waitFor(() => expect(button).toHaveProperty("disabled", false));
    fireEvent.click(button);
    return within(await screen.findByRole("dialog", { name: "确认修改 Tag" }));
  }
  const plan = await preview();
  expect(plan.getByText(/示例原作.*部作品.*改为.*新原作/)).toBeTruthy();
  click("取消", plan);
  click("取消", dialog("修改标签名称"));
  expect(dialog().getByLabelText("模糊关键词（原写法）")).toHaveProperty(
    "value",
    "示例原作",
  );
  expect(calls("tags_change")).toEqual([
    {
      args: {
        libraryUid: sampleLibrary.libraryUid,
        tagId: 1002,
        oldNamespace: "ip",
        oldName: "示例原作",
        namespace: "ip",
        name: "新原作",
        token: null,
      },
    },
  ]);
  click("确认修改", await preview());
  await screen.findByRole("button", { name: "修改模糊关键词 示例原作" });
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
  expect(calls("tags_change")).toHaveLength(3);
  expect(calls("tags_change")[2]).toMatchObject({
    args: { tagId: 1002, token: expect.any(String) },
  });
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("旧式同名规则只读回，不静默改写。跨分类相同写法以及修订已变化的编辑与删除均被拒绝", async () => {
  const legacy = {
    id: 17,
    pattern: " Ａbc ",
    namespace: "personal",
    name: "abc",
  };
  let stale = false;
  const calls = start((mock) => async (cmd, payload) => {
    const result = await mock(cmd, payload);
    if (cmd === "tag_aliases_list")
      return [
        ...(result as TagAliasDto[]),
        stale ? { ...legacy, pattern: "已更新" } : legacy,
      ];
    return result;
  });
  aliases();
  fireEvent.click(
    await screen.findByRole("button", { name: "修改模糊关键词 Ａbc" }),
  );
  const form = dialog("修改模糊关键词");
  const pattern = form.getByLabelText("模糊关键词（原写法）");
  expect(pattern).toHaveProperty("value", legacy.pattern);
  expect(form.getByLabelText("目标标签")).toHaveProperty("value", "abc");
  expect(form.getByRole("button", { name: "保存" })).toHaveProperty(
    "disabled",
    true,
  );
  enter(pattern, "示例原作旧称");
  click("保存", form);
  await form.findByText(/已经是「示例原作 · IP」的模糊关键词/);
  enter(pattern, "合成忽略标记");
  click("保存", form);
  await form.findByText(/已有忽略规则/);
  stale = true;
  enter(pattern, "新写法");
  click("保存", form);
  await form.findByText(/这条规则已变化/);
  click("取消", form);
  fireEvent.click(
    await screen.findByRole("button", { name: "删除模糊关键词 已更新" }),
  );
  stale = false;
  click("删除", dialog("删除模糊关键词"));
  await dialog("删除模糊关键词").findByText(/这条规则已变化/);
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
  expect(calls("tag_aliases_delete")).toHaveLength(0);
});

test("忽略转为已有标签保留记录号，写入失败保留原值，只按手动重试提交", async () => {
  let retry = true;
  const calls = start((mock) => (cmd, payload) => {
    if (cmd === "tag_aliases_upsert" && retry) {
      retry = false;
      throw offline;
    }
    return mock(cmd, payload);
  });
  aliases();
  fireEvent.click(
    await screen.findByRole("button", { name: "修改模糊关键词 合成忽略标记" }),
  );
  const form = dialog("修改模糊关键词");
  fireEvent.click(form.getByLabelText("已有标签"));
  fireEvent.click(
    await form.findByRole("button", { name: "选择 示例作者 · 作者" }),
  );
  click("保存", form);
  await screen.findByText("合成断开");
  expect(calls("tag_aliases_upsert")).toHaveLength(1);
  expect(form.getByRole("group", { name: "示例作者 · 作者" })).toBeTruthy();
  click("保存", form);
  await screen.findByText("已排队重新识别 Tag");
  expect(calls("tag_aliases_upsert")).toEqual(
    Array(2).fill({
      args: {
        id: 2,
        pattern: "合成忽略标记",
        namespace: "author",
        name: "示例作者",
      },
    }),
  );
});

test("提交前关闭缓慢的目标核对，迟到的读取不能写入或影响下一次编辑", async () => {
  let release!: (value: TagDto[]) => void;
  const calls = start((mock) => (cmd, payload) => {
    if (
      cmd === "tags_list" &&
      (payload as { args: TagsListArgs }).args.prefix === "示例作者"
    )
      return new Promise((resolve) => {
        release = resolve;
      });
    return mock(cmd, payload);
  });
  const form = add();
  fireEvent.click(
    await form.findByRole("button", { name: "选择 示例作者 · 作者" }),
  );
  enter(form.getByLabelText("模糊关键词（原写法）"), "新写法");
  click("保存", form);
  await waitFor(() => expect(release).toBeTypeOf("function"));
  click("取消", form);
  click("增加模糊关键词");
  release([{ id: 1, name: "示例作者", namespace: "author", workCount: 1 }]);
  await dialog().findByRole("button", { name: "选择 示例作者 · 作者" });
  expect(dialog().getByLabelText("模糊关键词（原写法）")).toHaveProperty(
    "value",
    "",
  );
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
});

test("写入时后端发现名称组冲突，显示实际归属并保留草稿；读取规则失败不继续写入", async () => {
  let unavailable = false;
  const calls = start((mock) => (cmd, payload) => {
    if (cmd === "tag_aliases_list" && unavailable) throw offline;
    if (cmd === "tag_aliases_upsert")
      throw {
        ...offline,
        code: "conflict",
        detail: "『合成写法』已经是『合成正式名』的名字",
      };
    return mock(cmd, payload);
  });
  const form = add();
  fireEvent.click(
    await form.findByRole("button", { name: "选择 示例原作 · IP" }),
  );
  const pattern = form.getByLabelText("模糊关键词（原写法）");
  enter(pattern, "合成写法");
  unavailable = true;
  click("保存", form);
  await screen.findByText("合成断开");
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
  unavailable = false;
  click("保存", form);
  expect(
    (
      await form.findByText("『合成写法』已经是『合成正式名』的名字")
    ).getAttribute("role"),
  ).toBe("alert");
  expect(pattern).toHaveProperty("value", "合成写法");
  click("取消", form);
  expect(calls("tag_aliases_upsert")).toHaveLength(1);
});

test("关闭搜索扩展时说明预览条件，原写法查找从侧键返回后保留未删节的长输入", async () => {
  localStorage.setItem(samplePrefix + "search.expandIp", "false");
  const calls = start();
  const form = add();
  fireEvent.click(
    await form.findByRole("button", { name: "选择 示例作者 · 作者" }),
  );
  const pattern = form.getByLabelText("模糊关键词（原写法）");
  const long = "完整写法".repeat(60) + "末尾";
  enter(pattern, long);
  expect(
    form.getByText(
      /搜索包含模糊关键词时，搜「完整.*….*末尾」也能找到「示例作者」/,
    ),
  ).toBeTruthy();
  click("找已有标签", form);
  expect(dialog("查找已有标签").getByRole("searchbox")).toHaveProperty(
    "value",
    long,
  );
  fireEvent.mouseDown(window, { button: 3 });
  expect(screen.getAllByRole("dialog")).toHaveLength(1);
  expect(pattern).toHaveProperty("value", long);
  fireEvent.mouseDown(window, { button: 3 });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
});

test("从原写法转向已有正式名时显示合并、批次与历史，过期令牌不重放", async () => {
  const calls = start((mock) => async (cmd, payload) => {
    if (cmd !== "tags_change") return mock(cmd, payload);
    const { args } = payload as { args: TagsChangeArgs };
    if (args.token)
      throw { ...offline, code: "conflict", message: "改名确认已过期" };
    return {
      ...((await mock(cmd, payload)) as object),
      token: "合成预检令牌",
      historyWorks: 2,
      cancellableBatchIds: [6],
    };
  });
  const form = add();
  fireEvent.click(form.getByLabelText("手动指定"));
  enter(form.getByLabelText("模糊关键词（原写法）"), "示例原作旧称");
  enter(form.getByLabelText("目标标签"), "示例原作");
  click("找已有标签", form);
  fireEvent.click(
    await dialog("查找已有标签").findByRole("button", {
      name: "改名 示例原作旧称 · IP",
    }),
  );
  const editor = dialog("修改标签名称");
  const preview = editor.getByRole("button", { name: "查看改名影响" });
  await waitFor(() => expect(preview).toHaveProperty("disabled", false));
  fireEvent.click(preview);
  const plan = within(await screen.findByRole("dialog", { name: "合并 Tag" }));
  expect(plan.getByText(/合并不能撤销/)).toBeTruthy();
  expect(plan.getByText(/另同步 2 部作品/)).toBeTruthy();
  expect(plan.getByText(/取消 1 个未完成的批次.*#6/)).toBeTruthy();
  expect(calls("tags_change")).toHaveLength(1);
  click("合并", plan);
  await screen.findByText("改名确认已过期");
  expect(editor.getByLabelText("新显示名")).toHaveProperty("value", "示例原作");
  expect(calls("tags_change")).toHaveLength(2);
  expect(calls("tags_change")[1]).toMatchObject({
    args: { token: "合成预检令牌", tagId: 1001 },
  });
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
});

function point(node: HTMLElement, x: number, detail = 1) {
  const event = { clientX: x, clientY: 410, detail };
  fireEvent.mouseDown(node, event);
  fireEvent.mouseUp(node, event);
  return fireEvent.click(node, event);
}

test.each([1, 2])(
  "预检后同点第 2 击（detail=%i）不确认合并，另点确认只用本次令牌",
  async (detail) => {
    const calls = start();
    const form = add();
    fireEvent.click(form.getByLabelText("手动指定"));
    enter(form.getByLabelText("模糊关键词（原写法）"), "示例原作旧称");
    enter(form.getByLabelText("目标标签"), "示例原作");
    click("找已有标签", form);
    fireEvent.click(
      await dialog("查找已有标签").findByRole("button", {
        name: "改名 示例原作旧称 · IP",
      }),
    );
    const preview = dialog("修改标签名称").getByRole("button", {
      name: "查看改名影响",
    });
    await waitFor(() => expect(preview).toHaveProperty("disabled", false));
    point(preview, 662);
    const confirm = within(
      await screen.findByRole("dialog", { name: "合并 Tag" }),
    ).getByRole("button", { name: "合并" });
    expect(point(confirm, 663, detail)).toBe(false);
    expect(calls("tags_change")).toEqual([
      { args: expect.objectContaining({ token: null }) },
    ]);
    expect(fireEvent.keyDown(confirm, { key: "Enter", repeat: true })).toBe(
      false,
    );
    point(confirm, 680);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(calls("tags_change")).toHaveLength(2);
    expect(calls("tags_change")[1]).toMatchObject({
      args: { tagId: 1001, name: "示例原作", token: expect.any(String) },
    });
    expect(calls("tag_aliases_upsert")).toHaveLength(0);
  },
);

test("组合与输入法不抢焦点，已有目标与取消后的连击和按住回车不改草稿", async () => {
  const calls = start();
  const form = add();
  const field = form.getByLabelText("模糊关键词（原写法）");
  enter(field, "想要保留");
  const search = form.getByRole("searchbox");
  const option = await form.findByRole("button", {
    name: "选择 示例作者 · 作者",
  });
  search.focus();
  for (const flags of [
    { ctrlKey: true },
    { shiftKey: true },
    { altKey: true },
    { metaKey: true },
    { isComposing: true },
    { keyCode: 229 },
  ]) {
    expect(fireEvent.keyDown(search, { key: "ArrowDown", ...flags })).toBe(
      true,
    );
    expect(document.activeElement).toBe(search);
  }
  point(option, 400);
  const ignore = form.getByLabelText("忽略此写法");
  expect(point(ignore.closest("label")!, 400, 2)).toBe(false);
  expect(ignore).toHaveProperty("checked", false);
  click("更换", form);
  point(dialog("查找已有标签").getByRole("button", { name: "取消" }), 690);
  const save = form.getByRole("button", { name: "保存" });
  expect(point(save, 690)).toBe(false);
  expect(fireEvent.keyDown(field, { key: "Enter", repeat: true })).toBe(false);
  expect(fireEvent.keyDown(field, { key: " ", repeat: true })).toBe(true);
  expect(field).toHaveProperty("value", "想要保留");
  expect(calls("tag_aliases_upsert")).toEqual([]);
  expect(fireEvent.keyDown(field, { key: "Enter" })).toBe(true);
  fireEvent.submit(field.closest("form")!);
  await screen.findByRole("button", { name: "修改模糊关键词 想要保留" });
  expect(calls("tag_aliases_upsert")).toHaveLength(1);
});

test("已有 Tag 选择确认合并和名字保存均拦截穿透，取消后按住回车不打开下一步", async () => {
  const calls = start();
  click("词库与规则");
  fireEvent.click(
    await screen.findByRole("button", { name: "合并到… 示例原作旧称" }),
  );
  point(
    await dialog("选择要合并到的 Tag").findByRole("button", {
      name: "选择 IP：示例原作",
    }),
    678,
  );
  point(
    within(await screen.findByRole("dialog", { name: "合并 Tag" })).getByRole(
      "button",
      { name: "合并" },
    ),
    678,
  );
  expect(calls("tags_change")).toHaveLength(1);
  click("取消", dialog("合并 Tag"));
  click("改名 示例原作旧称");
  const edit = dialog("名字 — IP：示例原作旧称");
  enter(edit.getByLabelText("改显示名为"), "示例原作");
  const save = edit.getByRole("button", { name: "保存" });
  point(save, 655);
  point(
    within(await screen.findByRole("dialog", { name: "合并 Tag" })).getByRole(
      "button",
      { name: "合并" },
    ),
    655,
    2,
  );
  click("取消", dialog("合并 Tag"));
  expect(fireEvent.keyDown(save, { key: "Enter", repeat: true })).toBe(false);
  expect(calls("tags_change")).toEqual(
    Array(2).fill({ args: expect.objectContaining({ token: null }) }),
  );
  point(save, 655);
  await screen.findByRole("dialog", { name: "合并 Tag" });
  fireEvent.mouseDown(window, { button: 3 });
  expect(screen.queryByRole("dialog", { name: "合并 Tag" })).toBeNull();
  point(save, 655);
  await screen.findByRole("dialog", { name: "合并 Tag" });
  expect(calls("tags_change")).toEqual(
    Array(4).fill({ args: expect.objectContaining({ token: null }) }),
  );
});

function gate() {
  let release!: () => void;
  const promise = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { promise, release };
}

test.each(["添加", "删除"])(
  "模糊关键词%s核对可关闭，旧响应不得解锁重试，真写入期间不可取消",
  async (action) => {
    const adding = action === "添加";
    const first = gate(),
      second = gate(),
      write = gate();
    let waiting: ReturnType<typeof gate> | undefined;
    const mutation = adding ? "tag_aliases_upsert" : "tag_aliases_delete";
    const calls = start((mock) => async (cmd, payload) => {
      if (cmd === "tag_aliases_list" && waiting) await waiting.promise;
      if (cmd === mutation) await write.promise;
      return mock(cmd, payload);
    });
    if (adding) click("词库与规则");
    else aliases();
    const title = adding ? "名字 — IP：示例原作" : "删除模糊关键词";
    async function begin(check: ReturnType<typeof gate>) {
      fireEvent.click(
        await screen.findByRole("button", {
          name: adding ? "改名 示例原作" : "删除模糊关键词 示例原作旧称",
        }),
      );
      const form = dialog(title);
      if (adding) enter(form.getByLabelText("模糊关键词"), "新缩写");
      waiting = check;
      click(adding ? "增加模糊关键词" : action, form);
      await form.findByText(/正在核对模糊关键词/);
      return form;
    }
    click("取消", await begin(first));
    expect(screen.queryByRole("dialog", { name: title })).toBeNull();
    const current = await begin(second);
    await act(async () => first.release());
    expect(calls(mutation)).toEqual([]);
    expect(current.getByText(/正在核对模糊关键词/)).toBeTruthy();
    const count = calls("tag_aliases_list").length;
    if (!adding) click("核对中…", current);
    expect(calls("tag_aliases_list")).toHaveLength(count);
    await act(async () => second.release());
    await current.findByText(/正在写入/);
    expect(current.getByRole("button", { name: "取消" })).toHaveProperty(
      "disabled",
      true,
    );
    fireEvent.mouseDown(window, { button: 3 });
    expect(screen.getByRole("dialog", { name: title })).toBeTruthy();
    await act(async () => write.release());
    if (adding) await current.findByText("新缩写");
    else
      await waitFor(() =>
        expect(
          screen.queryByRole("button", { name: "删除模糊关键词 示例原作旧称" }),
        ).toBeNull(),
      );
    expect(calls(mutation)).toHaveLength(1);
  },
);

test("预检未返回就切库或卸载，不自动续写，空令牌也不能提交", async () => {
  const ready = gate();
  const calls = start((mock) => async (cmd, payload) => {
    const result = await mock(cmd, payload);
    if (cmd !== "tags_change") return result;
    const { args } = payload as { args: TagsChangeArgs };
    if (args.name === "空令牌") return { ...(result as object), token: "" };
    await ready.promise;
    return result;
  });
  const source = {
    id: 1001,
    namespace: "ip",
    name: "示例原作旧称",
    workCount: 0,
  } satisfies TagDto;
  const done = vi.fn();
  const hook = () =>
    renderHook((uid: string) => useTagChange(uid, done), {
      initialProps: sampleLibrary.libraryUid,
    });
  const one = hook(),
    two = hook();
  const change = (editing: ReturnType<typeof hook>, name: string) =>
    editing.result.current.change(source, { namespace: "ip", name });
  await act(async () => change(one, "空令牌"));
  expect(calls("tags_change")).toHaveLength(1);
  let a!: Promise<void>, b!: Promise<void>;
  act(() => {
    a = change(one, "切库");
    b = change(two, "离开");
  });
  await waitFor(() => expect(calls("tags_change")).toHaveLength(3));
  one.rerender("b".repeat(32));
  two.unmount();
  await act(async () => {
    ready.release();
    await Promise.all([a, b]);
  });
  expect(done).not.toHaveBeenCalled();
  expect(one.result.current.busy).toBe(false);
  expect(one.result.current.dialog).toBeFalsy();
  expect(calls("tags_change")).toHaveLength(3);
});

test("原词统一改名预检和确认同点不穿透，换点确认后两个原词一起回读新名", async () => {
  const calls = start((mock) => async (cmd, payload) => {
    const result = await mock(cmd, payload);
    return cmd === "tags_change"
      ? { ...(result as object), historyWorks: 1 }
      : result;
  });
  click("词库与规则");
  click("更多规则");
  click("次级 Tag");
  const table = within(
    await screen.findByRole("table", { name: "次级 Tag 表" }),
  );
  click("修改次级 Tag artist:spring", table);
  enter(table.getByLabelText("显示名称"), "春日作者");
  point(table.getByRole("button", { name: "保存" }), 630);
  const confirm = within(
    await screen.findByRole("dialog", { name: "确认修改 Tag" }),
  ).getByRole("button", { name: "确认修改" });
  expect(point(confirm, 630)).toBe(false);
  expect(calls("tags_change")).toEqual([
    { args: expect.objectContaining({ token: null }) },
  ]);
  point(confirm, 650);
  await waitFor(() => expect(table.getAllByText("春日作者")).toHaveLength(2));
  expect(calls("tags_change")).toHaveLength(2);
  expect(calls("tags_change")[1]).toMatchObject({
    args: { token: expect.any(String) },
  });
});

async function twoBlockedTerms() {
  click("词库与规则");
  click("更多规则");
  click("次级 Tag");
  const table = within(
    await screen.findByRole("table", { name: "次级 Tag 表" }),
  );
  for (const row of ["artist:spring", "artist:haru"]) {
    click("屏蔽 " + row, table);
    click("确认屏蔽", dialog("屏蔽原词"));
    await table.findByRole("button", { name: "取消屏蔽 " + row });
  }
  localStorage.setItem(
    "benzi.ui.ruleConfirm." + sampleLibrary.libraryUid + ".clear.取消屏蔽",
    "true",
  );
  click("原词屏蔽");
  const blocked = within(
    await screen.findByRole("table", { name: "屏蔽名单" }),
  );
  const rows = () =>
    blocked.getAllByRole("button", { name: /^取消屏蔽 artist:/ });
  expect(rows()).toHaveLength(2);
  return rows;
}

test("原词取消屏蔽不再提醒时行移位，同点连击和长按不得写第二条", async () => {
  const calls = start();
  const rows = await twoBlockedTerms();
  const [first, second] = rows();
  point(first, 866);
  await waitFor(() => expect(rows()).toHaveLength(1));
  expect(rows()[0]).toBe(second);
  expect(point(second, 866)).toBe(false);
  expect(fireEvent.keyDown(second, { key: "Enter", repeat: true })).toBe(false);
  expect(calls("local_mapping_save")).toHaveLength(3);
  // 空转、到底的滚轮没有改变命中位置，偏移后的下一次真实滚动才解除连击。
  fireEvent.wheel(second, { deltaY: 60 });
  expect(point(second, 866)).toBe(false);
  expect(calls("local_mapping_save")).toHaveLength(3);
  const scroller = second.closest("section")!;
  fireEvent.wheel(second, { deltaY: 60 });
  scroller.scrollTop += 60;
  fireEvent.scroll(scroller);
  point(second, 866);
  await waitFor(() => expect(calls("local_mapping_save")).toHaveLength(4));
  await waitFor(() => expect(second.isConnected).toBe(false));
});

test.each([
  ["写入", "local_mapping_save", 100, 1713],
  ["刷新", "local_vocabulary", -1, 1713],
  ["中段重排", "local_vocabulary", -1, 800],
  ["实际滚动", "local_mapping_save", -100, 1713],
] as const)(
  "原词免确认解除期间%s，区分列表收缩与主动滚动",
  async (_, command, delta, top) => {
    const wait = gate();
    let hold = false;
    const calls = start((mock) => async (cmd, payload) => {
      if (hold && cmd === command) await wait.promise;
      return mock(cmd, payload);
    });
    const rows = await twoBlockedTerms();
    const [first, second] = rows();
    const scroller = first.closest("section")!;
    let height = 2263;
    Object.defineProperties(scroller, {
      clientHeight: { value: 550 },
      scrollHeight: { get: () => height },
    });
    scroller.scrollTop = top;
    const count = calls(command).length;
    hold = true;
    point(first, 866);
    await waitFor(() => expect(calls(command)).toHaveLength(count + 1));
    fireEvent.wheel(first, { deltaY: delta });
    scroller.scrollTop = Math.min(top + delta, 1713);
    fireEvent.scroll(scroller);
    hold = false;
    wait.release();
    await waitFor(() => expect(rows()).toEqual([second]));
    height -= 53;
    // 底部由浏览器收回，中段模拟滚动锚点随内容上移。
    scroller.scrollTop =
      top === 800
        ? scroller.scrollTop - 53
        : Math.min(scroller.scrollTop, 1660);
    fireEvent.scroll(scroller);
    if (delta !== -100) {
      fireEvent.wheel(second, { deltaY: -1 });
      scroller.scrollTop -= 1;
      expect(point(second, 866)).toBe(false);
      expect(rows()).toEqual([second]);
      expect(calls("local_mapping_save")).toHaveLength(3);
      fireEvent.wheel(second, { deltaY: -50 });
      scroller.scrollTop -= 50;
      fireEvent.scroll(scroller);
    }
    point(second, 866);
    await waitFor(() => expect(second.isConnected).toBe(false));
    expect(calls("local_mapping_save")).toHaveLength(4);
  },
);

test.each([
  ["原按钮内小幅往返", 1130, [-5, 5], [], false],
  ["切换行后折返", 1130, [-54, 54], [], false],
  ["原按钮内净移动", 1130, [-11], [], false],
  ["已到另一行", 1130, [-53], [], true],
  ["分段到另一行", 1130, [-27, -26], [], true],
  ["刷新前后微动", 1713, [-3, -1], [-2, -1], false],
  ["刷新后独立滚动", 1713, [-4], [-53], true],
  ["到底前主动滚到上一行", 1713, [-53], [], true],
  ["到底前曾滚到上一行并折返", 1713, [-53, 53], [], false],
] as const)(
  "原词免确认解除，%s，按下一击实际目标核对请求和剩余名单",
  async (_, top, before, after, independent) => {
    const wait = gate();
    let hold = false;
    const calls = start((mock) => async (cmd, payload) => {
      if (hold && cmd === "local_vocabulary") await wait.promise;
      return mock(cmd, payload);
    });
    const rows = await twoBlockedTerms();
    const [first, second] = rows();
    const scroller = first.closest("section")!;
    let height = 2263;
    Object.defineProperties(scroller, {
      clientHeight: { value: 550 },
      scrollHeight: { get: () => height },
    });

    scroller.scrollTop = top;
    const wheel = async (target: HTMLElement, deltaY: number) => {
      fireEvent.wheel(target, { deltaY });
      // 首帧可能仍处于旧位置，随后真实 scroll 早于刷新。
      await new Promise(requestAnimationFrame);
      scroller.scrollTop += deltaY;
      fireEvent.scroll(scroller);
    };
    vi.spyOn(first, "getBoundingClientRect").mockReturnValue(
      new DOMRect(850, 394, 32, 32),
    );
    const count = calls("local_vocabulary").length;
    hold = true;
    point(first, 866);
    await waitFor(() =>
      expect(calls("local_vocabulary")).toHaveLength(count + 1),
    );
    const nextBounds = vi
      .spyOn(second, "getBoundingClientRect")
      .mockImplementation(
        () => new DOMRect(850, 394 + (top - 53 - scroller.scrollTop), 32, 32),
      );
    Object.defineProperty(document, "elementFromPoint", {
      configurable: true,
      value: (_: number, y: number) => {
        const rect = second.getBoundingClientRect();
        return y >= rect.top && y < rect.bottom ? second : first;
      },
    });
    try {
      for (const step of before) await wheel(first, step);
    } finally {
      Reflect.deleteProperty(document, "elementFromPoint");
    }
    hold = false;
    wait.release();
    await waitFor(() => expect(rows()).toEqual([second]));
    height -= 53;
    if (scroller.scrollTop > 1660) {
      scroller.scrollTop = 1660;
      fireEvent.scroll(scroller);
    }
    for (const step of after) await wheel(second, step);
    nextBounds.mockReturnValue(new DOMRect(850, 394, 32, 32));
    expect(point(second, 866, 2)).toBe(independent);
    if (independent) {
      await waitFor(() => expect(second.isConnected).toBe(false));
    } else {
      expect(rows()).toEqual([second]);
    }
    const writes = calls("local_mapping_save");
    const cleared = independent ? [first, second] : [first];
    expect(writes.slice(2)).toEqual(
      cleared.map((button, i) => ({
        args: {
          libraryUid: sampleLibrary.libraryUid,
          revision: 2 + i,
          cancelBatchIds: [],
          changes: [
            {
              action: "clear",
              name: null,
              namespace: null,
              rawTag: button.getAttribute("aria-label")!.split(" ")[1],
            },
          ],
        },
      })),
    );
  },
);

test.each([
  ["写入时禁用", "local_mapping_save", "same", false],
  ["重读时可用", "local_vocabulary", "same", true],
  ["按住期间换行", "local_vocabulary", "other", false],
  ["按在空白处", "local_vocabulary", "empty", false],
] as const)(
  "独立按住跨刷新，%s，只有按下时可用且未换目标才解除",
  async (_, command, pressed, valid) => {
    const pending = gate();
    let hold = false;
    const calls = start((mock) => async (cmd, payload) => {
      if (hold && cmd === command) await pending.promise;
      return mock(cmd, payload);
    });
    const rows = await twoBlockedTerms();
    const [first, second] = rows();
    const count = calls(command).length;
    hold = true;
    point(first, 810);
    await waitFor(() => expect(calls(command)).toHaveLength(count + 1));
    const down =
      pressed === "empty"
        ? first.closest("tr")!
        : pressed === "other"
          ? first
          : second.querySelector("svg")!;
    expect(second).toHaveProperty("disabled", command === "local_mapping_save");
    const pt = { clientX: 866, clientY: 410, button: 0, detail: 1 };
    fireEvent.pointerDown(down, { ...pt, pointerType: "touch" });
    hold = false;
    pending.release();
    await waitFor(() => expect(rows()).toEqual([second]));
    expect(second).toHaveProperty("disabled", false);
    if (down.isConnected)
      fireEvent.pointerUp(down, { ...pt, pointerType: "touch" });
    // 触控结束后合成鼠标事件按当前布局重新命中。
    expect(point(second, 866)).toBe(valid);
    if (!valid) {
      expect(rows()).toEqual([second]);
      expect(calls("local_mapping_save")).toHaveLength(3);
      // 新按下可能仍带有浏览器为失效触控累计的多击计数。
      fireEvent.pointerDown(second, pt);
      expect(point(second, 866, 2)).toBe(true);
    }
    await waitFor(() => expect(second.isConnected).toBe(false));
    expect(calls("local_mapping_save").slice(2)).toEqual(
      [first, second].map((button, i) => ({
        args: {
          libraryUid: sampleLibrary.libraryUid,
          revision: i + 2,
          cancelBatchIds: [],
          changes: [
            {
              action: "clear",
              name: null,
              namespace: null,
              rawTag: button.getAttribute("aria-label")!.split(" ")[1],
            },
          ],
        },
      })),
    );
  },
);

test("当前手势跨越同一按钮的动作反转时不写入，重新按下可操作", async () => {
  const pending = gate();
  let hold = false;
  const calls = start((mock) => async (cmd, payload) => {
    if (hold && cmd === "local_vocabulary") await pending.promise;
    return mock(cmd, payload);
  });
  for (const mode of ["block.屏蔽", "clear.取消屏蔽"]) {
    localStorage.setItem(
      "benzi.ui.ruleConfirm." + sampleLibrary.libraryUid + "." + mode,
      "true",
    );
  }
  click("词库与规则");
  click("更多规则");
  click("次级 Tag");
  const block = await screen.findByRole("button", {
    name: "屏蔽 artist:spring",
  });
  const count = calls("local_vocabulary").length;
  hold = true;
  fireEvent.click(block);
  await waitFor(() =>
    expect(calls("local_vocabulary")).toHaveLength(count + 1),
  );
  expect(block).toHaveProperty("disabled", false);
  const pt = { clientX: 866, clientY: 410, button: 0, detail: 1 };
  fireEvent.mouseDown(block, pt);
  hold = false;
  pending.release();
  const restored = await screen.findByRole("button", {
    name: "取消屏蔽 artist:spring",
  });
  expect(restored).toBe(block);
  fireEvent.mouseUp(restored, pt);
  expect(fireEvent.click(restored, pt)).toBe(false);
  expect(calls("local_mapping_save")).toHaveLength(1);
  expect(point(restored, 866)).toBe(true);
  await screen.findByRole("button", { name: "屏蔽 artist:spring" });
  expect(calls("local_mapping_save")).toHaveLength(2);
});

test("指针取消、松开时换目标和缺少按下都不激活，标签转发与辅助激活仍可用", async () => {
  const calls = start();
  const form = add();
  const manual = form.getByLabelText("手动指定");
  const label = manual.closest("label")!;
  const cancel = form.getByRole("button", { name: "取消" });
  const pt = { clientX: 360, clientY: 162, button: 0, detail: 1 };
  fireEvent.pointerDown(label, pt);
  fireEvent.pointerCancel(label, pt);
  expect(fireEvent.click(label, pt)).toBe(false);
  fireEvent.pointerDown(label, pt);
  fireEvent.pointerUp(cancel, pt);
  expect(point(label, 360)).toBe(false);
  expect(manual).toHaveProperty("checked", false);
  fireEvent.pointerDown(label, pt);
  fireEvent.pointerUp(label, pt);
  expect(point(label, 360)).toBe(true);
  expect(manual).toHaveProperty("checked", true);
  // Edge 转发 label 点击时保留 detail。替代测试环境默认产生的零计数点击。
  const ignore = form.getByLabelText("忽略此写法");
  const other = ignore.closest("label")!;
  other.addEventListener("click", (event) => event.preventDefault(), {
    once: true,
  });
  fireEvent.pointerDown(other, { ...pt, clientX: 505 });
  fireEvent.pointerUp(other, { ...pt, clientX: 505 });
  point(other, 505);
  expect(fireEvent.click(ignore, { ...pt, clientX: 505 })).toBe(true);
  expect(ignore).toHaveProperty("checked", true);
  fireEvent.click(cancel, { detail: 0 });
  expect(screen.queryByRole("dialog", { name: "增加模糊关键词" })).toBeNull();
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
});

test("解除后滚到另一行，第二次按下和点击对象不同不得续写", async () => {
  const calls = start();
  const rows = await twoBlockedTerms();
  const [first, second] = rows();
  point(first, 866);
  await waitFor(() => expect(rows()).toEqual([second]));
  const scroller = second.closest("section")!;
  fireEvent.wheel(second, { deltaY: 60 });
  scroller.scrollTop += 60;
  fireEvent.scroll(scroller);
  const down = { clientX: 866, clientY: 410, detail: 1 };
  fireEvent.mouseDown(scroller, down);
  fireEvent.mouseUp(second, down);
  expect(fireEvent.click(second, down)).toBe(false);
  expect(rows()).toEqual([second]);
  expect(calls("local_mapping_save")).toHaveLength(3);
});

test("取消更换后记录按下和松开位置，修饰键、空转、落空与偏移多击均不保存", async () => {
  const calls = start();
  const form = add();
  enter(form.getByLabelText("模糊关键词（原写法）"), "未确认");
  fireEvent.click(
    await form.findByRole("button", { name: "选择 示例作者 · 作者" }),
  );
  click("更换", form);
  const cancel = dialog("查找已有标签").getByRole("button", { name: "取消" });
  vi.spyOn(cancel, "getBoundingClientRect").mockReturnValue(
    new DOMRect(660, 390, 58, 36),
  );
  const down = { clientX: 690, clientY: 410, detail: 1 };
  fireEvent.mouseDown(cancel, down);
  fireEvent.mouseUp(cancel, { ...down, clientX: 696 });
  fireEvent.click(cancel, { ...down, clientX: 696 });
  const save = form.getByRole("button", { name: "保存" });
  for (const key of ["Shift", "Alt", "Control", "Meta"]) {
    fireEvent.keyDown(save, { key });
    fireEvent.keyUp(save, { key });
  }
  fireEvent.wheel(save, { deltaY: 1 });
  expect(fireEvent.mouseDown(save, down)).toBe(false);
  fireEvent.mouseUp(save, { ...down, clientX: 705 });
  expect(fireEvent.click(save, { ...down, clientX: 705 })).toBe(false);
  point(save.parentElement!, 690);
  expect(point(save, 690)).toBe(false);
  expect(point(save, 698)).toBe(false);
  expect(point(save, 724, 2)).toBe(false);
  expect(point(save, 714, 3)).toBe(false);
  expect(calls("tag_aliases_upsert")).toHaveLength(0);
  expect(form.getByLabelText("模糊关键词（原写法）")).toHaveProperty(
    "value",
    "未确认",
  );
  point(save, 732);
  await screen.findByRole("button", { name: "修改模糊关键词 未确认" });
  expect(calls("tag_aliases_upsert")).toHaveLength(1);
});

test("原词表头可连续排序，同一行按钮由屏蔽反转为解除时需要另一次操作", async () => {
  const calls = start();
  for (const mode of ["block.屏蔽", "clear.取消屏蔽"]) {
    localStorage.setItem(
      "benzi.ui.ruleConfirm." + sampleLibrary.libraryUid + "." + mode,
      "true",
    );
  }
  click("词库与规则");
  click("更多规则");
  click("次级 Tag");
  const table = within(
    await screen.findByRole("table", { name: "次级 Tag 表" }),
  );
  const head = table.getByRole("button", { name: "原名称" });
  const order = () =>
    table
      .getAllByRole("row")
      .slice(1)
      .map((row) => row.children[3].textContent);
  point(head, 522);
  const first = order();
  expect(head.closest("th")?.getAttribute("aria-sort")).toBe("ascending");
  point(head, 522);
  expect(head.closest("th")?.getAttribute("aria-sort")).toBe("descending");
  expect(order()).toEqual(first.reverse());
  const block = table.getByRole("button", { name: "屏蔽 artist:spring" });
  point(block, 866);
  const clear = await table.findByRole("button", {
    name: "取消屏蔽 artist:spring",
  });
  expect(clear).toBe(block);
  expect(point(clear, 866)).toBe(false);
  expect(point(clear, 876, 2)).toBe(false);
  expect(calls("local_mapping_save")).toHaveLength(1);
  point(clear, 898);
  await table.findByRole("button", { name: "屏蔽 artist:spring" });
  expect(calls("local_mapping_save")).toHaveLength(2);
});

test("同一列表翻页失败能在原位置重试，下一击不会代选新条目", async () => {
  let failed = false;
  const calls = start((mock) => async (cmd, payload) => {
    if (cmd !== "tags_usage") return mock(cmd, payload);
    const { args } = payload as { args: TagsUsageArgs };
    if (args.cursor === null) return { items: [usage(author)], next: 97 };
    if (!failed) {
      failed = true;
      throw offline;
    }
    return { items: [usage(travel)], next: null };
  });
  const form = add();
  const more = await form.findByRole("button", { name: "加载更多" });
  point(more, 480);
  const retry = await form.findByRole("button", { name: "重试" });
  point(retry, 480);
  const choice = await form.findByRole("button", { name: "选择 旅行 · 内容" });
  expect(point(choice, 480)).toBe(false);
  expect(form.queryByRole("group", { name: "旅行 · 内容" })).toBeNull();
  point(choice, 555);
  expect(form.getByRole("group", { name: "旅行 · 内容" })).toBeTruthy();
  expect(calls("tag_aliases_upsert")).toEqual([]);
});
