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
import type {
  LocalVocabulary,
  SuggestionsListArgs,
  SuggestionDto,
  TagsUsageArgs,
} from "../../ipc";
import { createLibraryMock } from "../../mocks/libraryMock";

let lifetime: AbortController;
type Mock = ReturnType<typeof createLibraryMock>;

afterEach(() => {
  cleanup();
  lifetime.abort();
  clearMocks();
  localStorage.clear();
});

function openTagSettings(wrap?: (mock: Mock) => Mock) {
  lifetime = new AbortController();
  const mock = createLibraryMock(3, lifetime.signal);
  const invoke = vi.fn(wrap?.(mock) ?? mock);
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Tag 管理" }));
  return invoke;
}
function tags() {
  click(
    within(screen.getByRole("navigation", { name: "Tag 功能" })),
    "已有 Tag",
  );
}
function aliases() {
  click(screen, "词库与规则");
  click(screen, "别名");
}

function click(
  container: ReturnType<typeof within> | typeof screen,
  name: string,
) {
  fireEvent.click(container.getByRole("button", { name }));
}

test("真实通知宿主中保存规则后立即抽样，扩大确认不携带旧成功提示", async () => {
  const invoke = openTagSettings((mock) => (name, payload) => {
    if (name === "local_import_discover")
      return {
        validWorks: 96,
        skipped: 0,
        missing: 12,
        abnormal: 0,
        issues: [],
        sample: {
          token: "sample",
          total: 108,
          counts: {
            checked: 30,
            valid: 30,
            existing: 0,
            blocked: 0,
            pending: 0,
            added: 30,
            conflicts: 0,
            failed: 0,
            skipped: 0,
          },
          works: Array.from({ length: 30 }, (_, i) => ({
            workId: i + 1,
            title: "合成作品" + i,
            editions: [],
            tags: [],
          })),
        },
      };
    if (name === "local_import_execute") return { batchId: 6 };
    return mock(name, payload);
  });
  fireEvent.click(
    await screen.findByRole("switch", { name: "启用本地元数据" }),
  );
  await screen.findByText("已保存本地元数据设置");
  click(screen, "自动打 Tag 规则");
  click(screen, "推荐");
  click(screen, "保存规则");
  click(
    within(await screen.findByRole("dialog", { name: "首次启用自动采纳" })),
    "确认保存",
  );
  const panel = within(screen.getByRole("region", { name: "本地元数据" }));
  await panel.findByText("已保存本地元数据设置");
  click(panel, "检查并预览");
  const expand = await panel.findByRole("button", { name: /扩大到所选范围/ });
  fireEvent.click(expand);
  const dialog = await screen.findByRole("dialog", { name: "扩大到所选范围" });
  expect(within(dialog).getByText(/样本之外的作品未经逐部预览/)).toBeTruthy();
  expect(dialog.querySelector(".toast")).toBeNull();
  expect(screen.queryByText("已保存本地元数据设置")).toBeNull();
  click(within(dialog), "取消");
  expect(
    invoke.mock.calls.some(([name]) => name === "local_import_execute"),
  ).toBe(false);
  fireEvent.click(expand);
  click(
    within(await screen.findByRole("dialog", { name: "扩大到所选范围" })),
    "确认扩大范围",
  );
  await panel.findByText("已创建批次 #6");
  expect(invoke).toHaveBeenCalledWith("local_import_execute", {
    args: expect.objectContaining({ full: true, token: "sample" }),
  });
});

test.each([true, false])(
  "打开自动接受时询问现有建议，用户选择接受：%s",
  async (accept) => {
    const invoke = openTagSettings();
    fireEvent.click(
      await screen.findByRole("button", { name: "自动打 Tag 规则" }),
    );
    click(screen, "文件名与在线");
    const auto = await screen.findByRole("switch", { name: "内容" });
    expect(auto.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(auto);
    const dialog = within(
      await screen.findByRole("dialog", { name: "内容的待确认建议" }),
    );
    expect(
      dialog.getByText(/同时接受已查到的 2 条文件名与在线建议/),
    ).toBeTruthy();
    expect(auto.getAttribute("aria-checked")).toBe("true");
    expect(invoke).toHaveBeenCalledWith("settings_set", {
      args: expect.objectContaining({
        suggestAutoAccept: ["content"],
        thumbSize: 360,
      }),
    });
    const calls = () =>
      invoke.mock.calls.filter(([name]) =>
        name.startsWith("suggestions_accept"),
      );
    expect(calls()).toHaveLength(0);
    click(dialog, accept ? "接受" : "取消");
    if (accept) {
      await waitFor(() =>
        expect(calls()).toEqual([
          ["suggestions_accept_non_local", { args: { ids: [4, 3] } }],
        ]),
      );
      await screen.findByRole("button", { name: "待确认 2" });
    } else {
      expect(calls()).toHaveLength(0);
      expect(auto.getAttribute("aria-checked")).toBe("true");
    }
  },
);

test("新增别名保存，冲突显示在原写法输入框下，可编辑和删除", async () => {
  const invoke = openTagSettings();
  aliases();
  click(screen, "新增别名");
  const dialog = within(screen.getByRole("dialog", { name: "新增别名" }));
  const pattern = dialog.getByRole("textbox", { name: "原写法" });
  fireEvent.change(pattern, { target: { value: "示例原作旧称" } });
  click(dialog, "保存");
  const conflict = await dialog.findByRole("alert");
  expect(conflict.textContent).toBe("这个写法已经有别名了");
  expect(pattern.getAttribute("aria-describedby")).toBe(conflict.id);
  fireEvent.change(pattern, { target: { value: "合成旧写法" } });
  fireEvent.change(dialog.getByRole("combobox", { name: "命名空间" }), {
    target: { value: "ip" },
  });
  fireEvent.change(dialog.getByRole("textbox", { name: "目标 Tag 名" }), {
    target: { value: "示例原作" },
  });
  click(dialog, "保存");
  expect(invoke).toHaveBeenCalledWith("tag_aliases_upsert", {
    args: {
      id: null,
      pattern: "合成旧写法",
      namespace: "ip",
      name: "示例原作",
    },
  });
  await screen.findByText("已排队重新识别 Tag");
  fireEvent.click(
    await screen.findByRole("button", { name: "编辑别名 合成旧写法" }),
  );
  const edit = within(screen.getByRole("dialog", { name: "编辑别名" }));
  fireEvent.change(edit.getByRole("combobox", { name: "命名空间" }), {
    target: { value: "" },
  });
  click(edit, "保存");
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "编辑别名" })).toBeNull(),
  );
  const remove = await screen.findByRole("button", {
    name: "删除别名 合成旧写法",
  });
  expect(remove.closest("tr")?.textContent).toContain("忽略");
  fireEvent.click(remove);
  click(within(screen.getByRole("dialog", { name: "删除别名" })), "删除");
  await waitFor(() =>
    expect(
      screen.queryByRole("button", { name: "删除别名 合成旧写法" }),
    ).toBeNull(),
  );
});

test("显示别名合并建议，合并确认后调用命令并刷新列表", async () => {
  const invoke = openTagSettings();
  tags();
  const row = (await screen.findByText("可以合并到 示例原作")).closest("tr")!;
  click(within(row), "合并 示例原作旧称");
  const dialog = within(
    await screen.findByRole("dialog", { name: "合并 Tag" }),
  );
  expect(
    dialog.getByText(/示例原作旧称.*0 部作品.*合并到.*示例原作.*合并不能撤销/),
  ).toBeTruthy();
  expect(invoke.mock.calls.filter(([name]) => name === "tags_change")).toEqual([
    ["tags_change", { args: expect.objectContaining({ token: null }) }],
  ]);
  click(dialog, "取消");
  click(within(row), "合并到… 示例原作旧称");
  const chooser = within(
    screen.getByRole("dialog", { name: "选择要合并到的 Tag" }),
  );
  fireEvent.click(
    await chooser.findByRole("button", { name: "选择 IP：示例原作" }),
  );
  click(
    within(await screen.findByRole("dialog", { name: "合并 Tag" })),
    "合并",
  );
  expect(invoke).toHaveBeenCalledWith("tags_change", {
    args: expect.objectContaining({
      tagId: 1001,
      namespace: "ip",
      name: "示例原作",
      token: expect.any(String),
    }),
  });
  await waitFor(() =>
    expect(screen.queryByText("可以合并到 示例原作")).toBeNull(),
  );
});

test("已有标签按命名空间和搜索词筛选，按后端游标继续加载", async () => {
  const invoke = openTagSettings((mock) => (name, payload) => {
    if (name === "tags_usage") {
      const { args } = payload as { args: TagsUsageArgs };
      if (args.namespace === "ip" && args.query === "示例") {
        return {
          items: [
            {
              tag: {
                id: args.cursor === null ? 20 : 21,
                namespace: "ip",
                name: args.cursor === null ? "合成首页" : "合成次页",
                workCount: 1,
              },
              works: 1,
              aliasOf: null,
              aliases: [],
              ipNames: null,
              otherNames: [],
            },
          ],
          next: args.cursor === null ? 7 : null,
        };
      }
    }
    return mock(name, payload);
  });
  tags();
  await screen.findByText("可以合并到 示例原作");
  fireEvent.change(screen.getByRole("combobox", { name: "命名空间" }), {
    target: { value: "ip" },
  });
  fireEvent.change(screen.getByRole("searchbox", { name: "搜索 Tag" }), {
    target: { value: "示例" },
  });
  await screen.findByText("合成首页");
  click(screen, "加载更多");
  await screen.findByText("合成次页");
  expect(screen.getByText("合成首页")).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith("tags_usage", {
    args: { namespace: "ip", query: "示例", cursor: 7, limit: 50 },
  });
});

test("合并建议缺少目标命名空间时先选择目标", async () => {
  const invoke = openTagSettings(
    (mock) => (name, payload) =>
      name === "tag_aliases_list" ? [] : mock(name, payload),
  );
  aliases();
  await screen.findByText("还没有别名");
  tags();
  fireEvent.click(
    await screen.findByRole("button", { name: "合并 示例原作旧称" }),
  );
  const chooser = within(
    screen.getByRole("dialog", { name: "选择要合并到的 Tag" }),
  );
  expect(chooser.getByRole("searchbox", { name: "搜索 Tag" })).toHaveProperty(
    "value",
    "示例原作",
  );
  expect(invoke.mock.calls.some(([name]) => name === "tags_change")).toBe(
    false,
  );
});

test("改成同命名空间已有标签名时先确认，普通改名后刷新旧名别名", async () => {
  const invoke = openTagSettings();
  const updated = vi.fn();
  window.addEventListener("benzi:tag-changed", updated, {
    signal: lifetime.signal,
  });
  tags();
  fireEvent.click(
    await screen.findByRole("button", { name: "名字 示例原作旧称" }),
  );
  const editor = () =>
    within(screen.getByRole("dialog", { name: /^名字 — IP：/ }));
  const enterName = (value: string) =>
    fireEvent.change(editor().getByRole("textbox", { name: "改显示名为" }), {
      target: { value },
    });
  enterName("示例原作");
  click(editor(), "保存");
  const confirm = within(
    await screen.findByRole("dialog", { name: "合并 Tag" }),
  );
  expect(invoke.mock.calls.filter(([name]) => name === "tags_change")).toEqual([
    ["tags_change", { args: expect.objectContaining({ token: null }) }],
  ]);
  click(confirm, "取消");
  expect(updated).not.toHaveBeenCalled();
  enterName("合成新原作");
  click(editor(), "保存");
  await screen.findByRole("button", { name: "名字 合成新原作" });
  expect(updated.mock.calls[0][0].detail).toMatchObject({
    from: { id: 1001, name: "示例原作旧称" },
    to: { id: 1001, name: "合成新原作" },
  });
  expect(invoke).toHaveBeenCalledWith("tags_change", {
    args: expect.objectContaining({
      tagId: 1001,
      name: "合成新原作",
      token: expect.any(String),
    }),
  });
  aliases();
  const alias = await screen.findByRole("button", {
    name: "编辑别名 示例原作旧称",
  });
  await waitFor(() =>
    expect(alias.closest("tr")?.textContent).toContain("IP合成新原作"),
  );

  tags();
  fireEvent.click(
    await screen.findByRole("button", { name: "名字 合成新原作" }),
  );
  enterName("示例原作");
  click(editor(), "保存");
  click(
    within(await screen.findByRole("dialog", { name: "合并 Tag" })),
    "合并",
  );
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("tags_change", {
      args: expect.objectContaining({
        oldName: "合成新原作",
        name: "示例原作",
        tagId: 1001,
        token: expect.any(String),
      }),
    }),
  );
  await waitFor(() => expect(updated).toHaveBeenCalledTimes(2));
  expect(updated.mock.calls[1][0].detail).toMatchObject({
    from: { id: 1001, name: "合成新原作" },
    to: { id: 1002, name: "示例原作" },
  });
  expect(
    invoke.mock.calls.some(
      ([cmd]) => cmd === "tags_rename" || cmd === "tags_merge",
    ),
  ).toBe(false);
});

test("名字对话框合并中日官方名，支持添加、冲突、删除、切换显示名与名字筛选", async () => {
  const invoke = openTagSettings((mock) => async (name, payload) => {
    const result = await mock(name, payload);
    if (name === "tags_usage") {
      const page = result as import("../../ipc").TagUsagePage;
      for (const item of page.items)
        if (item.tag.id === 1002)
          item.ipNames = { en: "Genshin Impact", zh: "原神", ja: "原神" };
    }
    return result;
  });
  tags();
  const open = await screen.findByRole("button", { name: "名字 示例原作" });
  expect(open.closest("tr")?.textContent).toContain("示例原作旧称");
  fireEvent.click(open);
  const modal = screen.getByRole("dialog", { name: "名字 — IP：示例原作" });
  expect(
    modal.querySelector<HTMLElement>(".modal-content")?.style.padding,
  ).toBe("20px");
  const dialog = within(modal);
  expect(dialog.getByText("中 / 日")).toBeTruthy();
  expect(dialog.getAllByText("原神")).toHaveLength(1);
  const input = dialog.getByRole("textbox", { name: "新名字或缩写" });
  const add = (value: string) => {
    fireEvent.change(input, { target: { value } });
    click(dialog, "添加");
  };
  add("示例原作旧称");
  expect((await dialog.findByRole("alert")).textContent).toContain("已经是");
  add("舟");
  const added = await dialog.findByText("舟");
  expect(invoke).toHaveBeenCalledWith("tag_aliases_upsert", {
    args: { id: null, pattern: "舟", namespace: "ip", name: "示例原作" },
  });
  click(within(added.parentElement!), "删除");
  await waitFor(() => expect(dialog.queryByText("舟")).toBeNull());
  expect(invoke).toHaveBeenCalledWith("tag_aliases_delete", {
    args: { id: expect.any(Number) },
  });
  add("粥");
  click(within((await dialog.findByText("粥")).parentElement!), "设为显示名");
  await screen.findByRole("button", { name: "名字 粥" });
  expect(invoke).toHaveBeenCalledWith("tags_change", {
    args: expect.objectContaining({
      tagId: 1002,
      name: "粥",
      token: expect.any(String),
    }),
  });
  fireEvent.change(screen.getByRole("searchbox", { name: "搜索 Tag" }), {
    target: { value: "示例原作" },
  });
  await screen.findByText("粥");
  expect(invoke).toHaveBeenCalledWith("tags_usage", {
    args: { namespace: null, query: "示例原作", cursor: null, limit: 50 },
  });
  expect(screen.queryByText("示例作者")).toBeNull();
});

test("已有标签作品数链接切回资料库并仅筛选该标签", async () => {
  localStorage.setItem(
    "benzi.ui.libraryQuery",
    JSON.stringify({ text: "先前搜索", formats: ["zip"] }),
  );
  const invoke = openTagSettings();
  tags();
  const row = (await screen.findByText("示例作者")).closest("tr")!;
  click(within(row), "3 部");
  expect(
    await screen.findByRole("button", { name: "移除条件 包含 作者：示例作者" }),
  ).toBeTruthy();
  expect(screen.getByRole("combobox", { name: "搜索作品" })).toHaveProperty(
    "value",
    "",
  );
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("library_query", {
      args: expect.objectContaining({
        includeTags: [1],
        formats: [],
        text: null,
      }),
    }),
  );
});

test("保留旧设置入口，词库恢复已屏蔽原词前确认", async () => {
  const invoke = openTagSettings();
  click(screen, "设置");
  fireEvent.change(await screen.findByRole("searchbox", { name: "搜索设置" }), {
    target: { value: "Tag 管理" },
  });
  fireEvent.click(await screen.findByRole("button", { name: "打开 Tag 设置" }));
  click(screen, "词库与规则");
  await screen.findByRole("table", { name: "名称对照表" });
  fireEvent.click(await screen.findByRole("button", { name: "新增对照" }));
  fireEvent.change(screen.getByLabelText("原词"), { target: { value: "sky" } });
  fireEvent.change(screen.getByLabelText("请选择分类"), {
    target: { value: "content" },
  });
  fireEvent.change(screen.getByLabelText("Tag 名称"), {
    target: { value: "天空" },
  });
  click(screen, "记住对照");
  click(screen, "确认记住对照");
  await screen.findByText("天空");
  click(screen, "屏蔽 sky");
  click(screen, "确认屏蔽");
  await screen.findByRole("button", { name: "取消屏蔽 sky" });
  click(screen, "已屏蔽");
  await screen.findByText("天空");
  click(screen, "取消屏蔽 sky");
  expect(screen.getByText(/按屏蔽前的规则处理/)).toBeTruthy();
  click(screen, "确认取消屏蔽");
  await screen.findByText("没有符合条件的原名称。");
  click(screen, "名称对照表");
  await screen.findByText("天空");
  click(screen, "恢复默认 sky");
  click(screen, "确认恢复默认");
  await waitFor(() => expect(screen.queryByText("天空")).toBeNull());
  expect(invoke).toHaveBeenCalledWith("local_mapping_save", {
    args: {
      revision: 2,
      cancelBatchIds: [],
      libraryUid: "synthetic",
      changes: [
        { rawTag: "sky", action: "clear", namespace: null, name: null },
      ],
    },
  });
});

function author(id: number, origin: SuggestionDto["origin"]): SuggestionDto {
  return {
    id,
    origin,
    name: "合成作者" + id,
    namespace: "author",
    confidence: 0.7,
  };
}
async function enableAuthor() {
  fireEvent.click(
    await screen.findByRole("button", { name: "自动打 Tag 规则" }),
  );
  click(screen, "文件名与在线");
  const control = await screen.findByRole("switch", { name: "作者" });
  fireEvent.click(control);
  await waitFor(() =>
    expect(control.getAttribute("aria-checked")).toBe("true"),
  );
  return control;
}
test.each(["仅本地", "超量", "分页失败"])(
  "文件名与在线排除本地建议，列表不完整时不接受已有项 · %s",
  async (kind) => {
    const invoke = openTagSettings((mock) => (name, payload) => {
      if (name !== "suggestions_list") return mock(name, payload);
      const { cursor } = (payload as { args: SuggestionsListArgs }).args;
      if (cursor !== null)
        throw {
          code: "conflict",
          message: "读取第二页失败",
          retryable: true,
          detail: null,
        };
      const items =
        kind === "仅本地"
          ? [author(1, "local")]
          : Array.from({ length: kind === "超量" ? 1001 : 1 }, (_, i) =>
              author(i + 1, "filename"),
            );
      return {
        works: [{ workId: 3, items }],
        next: kind === "分页失败" ? 3 : null,
      };
    });
    const control = await enableAuthor();
    await waitFor(() => expect(control.hasAttribute("disabled")).toBe(false));
    expect(invoke).toHaveBeenCalledWith("suggestions_list", {
      args: { namespace: "author", highOnly: false, cursor: null, limit: 100 },
    });
    expect(
      screen.queryByRole("dialog", { name: "作者的待确认建议" }),
    ).toBeNull();
    expect(
      invoke.mock.calls.filter(([cmd]) => cmd.startsWith("suggestions_accept")),
    ).toEqual([]);
  },
);
test("跨页收集非本地建议，只提交确认前的去重 ID，不含弹窗期间新到的建议", async () => {
  const items = [author(31, "local"), author(32, "filename")];
  const invoke = openTagSettings((mock) => (name, payload) => {
    if (name === "suggestions_accept_non_local") return 3;
    if (name !== "suggestions_list") return mock(name, payload);
    const { cursor } = (payload as { args: SuggestionsListArgs }).args;
    return cursor === null
      ? { works: [{ workId: 3, items }], next: 3 }
      : {
          works: [
            {
              workId: 2,
              items: [
                author(32, "filename"),
                author(21, "online"),
                author(22, "title"),
                author(23, "local"),
              ],
            },
          ],
          next: null,
        };
  });
  await enableAuthor();
  const dialog = within(
    await screen.findByRole("dialog", { name: "作者的待确认建议" }),
  );
  expect(dialog.getByText(/已查到的 3 条文件名与在线建议/)).toBeTruthy();
  items.push(author(33, "filename"));
  click(dialog, "接受");
  await waitFor(() =>
    expect(
      invoke.mock.calls.filter(([cmd]) => cmd.startsWith("suggestions_accept")),
    ).toEqual([
      ["suggestions_accept_non_local", { args: { ids: [32, 21, 22] } }],
    ]),
  );
});

test("对照表双名搜索、分类状态与排序，行内候选和自定义保留原词前缀", async () => {
  const invoke = openTagSettings();
  click(screen, "词库与规则");
  const table = within(
    await screen.findByRole("table", { name: "名称对照表" }),
  );
  expect(table.getAllByRole("columnheader").map((c) => c.textContent)).toEqual([
    "关联作品",
    "状态",
    "分类",
    "原名称",
    "显示名称",
    "操作",
  ]);
  expect(table.getByText("春天 / 泉水")).toBeTruthy();
  click(table, "关联作品");
  expect(table.getAllByRole("row")[1].textContent).toContain("other:spring");
  const search = screen.getByRole("searchbox", {
    name: "查找原名称或显示名称",
  });
  fireEvent.change(search, { target: { value: "ARTIST：spring" } });
  expect(table.getAllByRole("row")).toHaveLength(2);
  fireEvent.change(search, { target: { value: "泉水" } });
  expect(table.getByText("other:spring")).toBeTruthy();
  fireEvent.change(search, { target: { value: "" } });
  fireEvent.change(screen.getByLabelText("筛选分类"), {
    target: { value: "author" },
  });
  expect(table.getAllByRole("row")).toHaveLength(3);
  fireEvent.change(screen.getByLabelText("筛选状态"), {
    target: { value: "ambiguous" },
  });
  expect(screen.getByText("没有符合条件的原名称。")).toBeTruthy();
  fireEvent.change(screen.getByLabelText("筛选分类"), {
    target: { value: "" },
  });
  click(table, "编辑 other:spring");
  click(table, "内容 · 泉水");
  expect(table.getByLabelText("显示名称")).toHaveProperty("value", "泉水");
  fireEvent.keyDown(table.getByLabelText("显示名称"), { key: "Escape" });
  expect(table.queryByLabelText("显示名称")).toBeNull();
  expect(document.activeElement).toBe(
    table.getByRole("button", { name: "编辑 other:spring" }),
  );
  click(table, "编辑 other:spring");
  fireEvent.change(table.getByLabelText("显示名称"), {
    target: { value: "合成新词" },
  });
  click(table, "保存");
  expect(invoke.mock.calls.some(([cmd]) => cmd === "local_mapping_save")).toBe(
    false,
  );
  click(screen, "确认记住对照");
  await waitFor(() => expect(table.queryByText("other:spring")).toBeNull());
  expect(invoke).toHaveBeenCalledWith("local_mapping_save", {
    args: {
      libraryUid: "synthetic",
      changes: [
        {
          rawTag: "other:spring",
          action: "map",
          name: "合成新词",
          namespace: "content",
        },
      ],
      revision: 0,
      cancelBatchIds: [],
    },
  });
  fireEvent.change(screen.getByLabelText("筛选状态"), {
    target: { value: "mapped" },
  });
  expect(table.getByText("合成新词")).toBeTruthy();
  expect(invoke.mock.calls.some(([cmd]) => cmd === "tags_change")).toBe(false);
});

test("共用标签默认统一改名，也能只指定单个原名称的对应", async () => {
  const invoke = openTagSettings();
  click(screen, "词库与规则");
  const table = within(
    await screen.findByRole("table", { name: "名称对照表" }),
  );
  click(table, "编辑 artist:spring");
  expect(table.getByText(/将更新 3 部作品，2 个原名称/)).toBeTruthy();
  fireEvent.change(table.getByLabelText("显示名称"), {
    target: { value: "合成作者" },
  });
  click(table, "保存");
  await waitFor(() => expect(table.getAllByText("合成作者")).toHaveLength(2));
  expect(
    invoke.mock.calls.filter(([cmd]) => cmd === "tags_change"),
  ).toHaveLength(2);
  click(table, "编辑 artist:haru");
  click(table, "单独指定对应");
  fireEvent.change(table.getByLabelText("显示名称"), {
    target: { value: "自定义" },
  });
  click(table, "保存");
  click(screen, "确认记住对照");
  await table.findByText("自定义");
  expect(table.getByText("artist:spring").closest("tr")?.textContent).toContain(
    "合成作者",
  );
  expect(
    invoke.mock.calls.filter(([cmd]) => cmd === "tags_change"),
  ).toHaveLength(2);
  expect(invoke).toHaveBeenCalledWith("local_mapping_save", {
    args: expect.objectContaining({
      changes: [
        {
          action: "map",
          name: "自定义",
          rawTag: "artist:haru",
          namespace: "author",
        },
      ],
    }),
  });
});

test("改名预检展示不确定关联、历史和未完成批次，过期令牌被拒后保留草稿且不会重放", async () => {
  const invoke = openTagSettings((mock) => async (name, payload) => {
    if (name !== "tags_change") return mock(name, payload);
    if ((payload as { args: { token: string | null } }).args.token)
      throw {
        code: "conflict",
        message: "预检已过期",
        detail: null,
        retryable: true,
      };
    return {
      ...((await mock(name, payload)) as object),
      uncertain: ["artist:unknown", "artist:spring"],
      historyWorks: 4,
      cancellableBatchIds: [17],
    };
  });
  click(screen, "词库与规则");
  const table = within(
    await screen.findByRole("table", { name: "名称对照表" }),
  );
  click(table, "编辑 artist:spring");
  fireEvent.change(table.getByLabelText("显示名称"), {
    target: { value: "合成新作者" },
  });
  click(table, "保存");
  const confirm = within(
    await screen.findByRole("dialog", { name: "确认修改 Tag" }),
  );
  expect(
    confirm.getByText(/部分历史.*artist:unknown.*artist:spring/),
  ).toBeTruthy();
  expect(confirm.getByText(/同步更新.*artist:spring/)).toBeTruthy();
  expect(confirm.getByText(/另同步 4 部作品/)).toBeTruthy();
  expect(confirm.getByText(/取消 1 个未完成的批次.*#17/)).toBeTruthy();
  expect(confirm.queryByRole("checkbox")).toBeNull();
  expect(
    invoke.mock.calls.filter(([cmd]) => cmd === "tags_change"),
  ).toHaveLength(1);
  click(confirm, "确认修改");
  await screen.findByText("预检已过期");
  expect(
    invoke.mock.calls.filter(([cmd]) => cmd === "tags_change"),
  ).toHaveLength(2);
  expect(table.getByLabelText("显示名称")).toHaveProperty(
    "value",
    "合成新作者",
  );
  expect(table.getAllByText("示例作者")).toHaveLength(2);
});

test("屏蔽前确认未完成任务，绑定当前词表修订并阻止从新增入口覆盖已屏蔽原词", async () => {
  const invoke = openTagSettings((mock) => async (name, payload) => {
    const result = await mock(name, payload);
    if (name === "local_vocabulary")
      return { ...(result as object), cancellableBatchIds: [9] };
    return result;
  });
  click(screen, "词库与规则");
  const table = within(
    await screen.findByRole("table", { name: "名称对照表" }),
  );
  click(table, "屏蔽 artist:spring");
  const dialog = within(
    await screen.findByRole("dialog", { name: "屏蔽原词" }),
  );
  expect(dialog.getByText(/取消 1 个未完成的批次/)).toBeTruthy();
  expect(dialog.queryByRole("checkbox")).toBeNull();
  click(dialog, "确认屏蔽");
  await table.findByRole("button", { name: "取消屏蔽 artist:spring" });
  expect(invoke).toHaveBeenCalledWith("local_mapping_save", {
    args: expect.objectContaining({ revision: 0, cancelBatchIds: [9] }),
  });
  click(screen, "新增对照");
  fireEvent.change(screen.getByLabelText("原词"), {
    target: { value: "artist:spring" },
  });
  fireEvent.change(screen.getByLabelText("请选择分类"), {
    target: { value: "author" },
  });
  fireEvent.change(screen.getByLabelText("Tag 名称"), {
    target: { value: "新名" },
  });
  expect(screen.getByRole("alert").textContent).toContain("请先取消屏蔽");
  expect(screen.getByRole("button", { name: "记住对照" })).toHaveProperty(
    "disabled",
    true,
  );
});

test("同库单词屏蔽不再提醒，不跳过批量恢复，取消不写入", async () => {
  const invoke = openTagSettings();
  click(screen, "词库与规则");
  const table = within(
    await screen.findByRole("table", { name: "名称对照表" }),
  );
  click(table, "屏蔽 artist:spring");
  fireEvent.click(screen.getByLabelText("当前资料库同类操作不再提醒"));
  click(screen, "确认屏蔽");
  await table.findByRole("button", { name: "取消屏蔽 artist:spring" });
  click(table, "屏蔽 artist:haru");
  await table.findByRole("button", { name: "取消屏蔽 artist:haru" });
  click(screen, "已屏蔽");
  fireEvent.click(
    await screen.findByRole("button", { name: "恢复筛选结果（2）" }),
  );
  const dialog = within(screen.getByRole("dialog", { name: "取消屏蔽" }));
  expect(dialog.queryByRole("checkbox")).toBeNull();
  click(dialog, "取消");
  expect(
    invoke.mock.calls.filter(([cmd]) => cmd === "local_mapping_save"),
  ).toHaveLength(2);
  click(screen, "恢复筛选结果（2）");
  click(screen, "确认取消屏蔽");
  await screen.findByText("没有符合条件的原名称。");
  expect(
    invoke.mock.calls.filter(([cmd]) => cmd === "local_mapping_save"),
  ).toHaveLength(3);
});

test("选择合并后目标被替换不自动提交，也不误改名", async () => {
  const invoke = openTagSettings((mock) => async (name, payload) => {
    const result = await mock(name, payload);
    if (name === "tags_change")
      return { ...(result as object), conflict: null };
    return result;
  });
  tags();
  fireEvent.click(
    await screen.findByRole("button", { name: "合并到… 示例原作旧称" }),
  );
  fireEvent.click(
    await screen.findByRole("button", { name: "选择 IP：示例原作" }),
  );
  await screen.findByText("合并目标已变化，请重新选择。");
  expect(invoke.mock.calls.filter(([cmd]) => cmd === "tags_change")).toEqual([
    ["tags_change", { args: expect.objectContaining({ token: null }) }],
  ]);
});

test("独立在线对照入口在离线且没有数据时提供空态，不主动下载", async () => {
  const invoke = openTagSettings();
  click(screen, "词库与规则");
  click(screen, "在线对照");
  await screen.findByText(/还没有在线对照.*中文词表/);
  expect(screen.getByRole("searchbox", { name: "从词表添加" })).toBeTruthy();
  expect(invoke.mock.calls.some(([cmd]) => cmd === "ehtag_update")).toBe(false);
});

test("新增原词按来源和词分别去空格查重，不能用空格覆盖屏蔽或普通对照", async () => {
  const invoke = openTagSettings();
  click(screen, "词库与规则");
  await screen.findByRole("table", { name: "名称对照表" });
  click(screen, "屏蔽 artist:spring");
  click(screen, "确认屏蔽");
  await screen.findByRole("button", { name: "取消屏蔽 artist:spring" });
  click(screen, "新增对照");
  const raw = screen.getByLabelText("原词");
  const save = screen.getByRole("button", { name: "记住对照" });
  fireEvent.change(screen.getByLabelText("请选择分类"), {
    target: { value: "author" },
  });
  fireEvent.change(screen.getByLabelText("Tag 名称"), {
    target: { value: "示例新词" },
  });
  fireEvent.change(raw, { target: { value: " ARTIST :  ＳＰＲＩＮＧ " } });
  expect(save).toHaveProperty("disabled", true);
  expect(screen.getByRole("alert").textContent).toContain("请先取消屏蔽");
  fireEvent.change(raw, { target: { value: "artist:  haru" } });
  expect(save).toHaveProperty("disabled", true);
  expect(screen.getByRole("alert").textContent).toContain("已有这个原名称");
  fireEvent.change(raw, { target: { value: "other:haru" } });
  expect(save).toHaveProperty("disabled", false);
  expect(
    invoke.mock.calls.filter(([cmd]) => cmd === "local_mapping_save"),
  ).toHaveLength(1);
});

test("仅在线手工对照注明来源，只有本地映射允许恢复默认", async () => {
  openTagSettings((mock) => async (name, payload) => {
    if (name !== "local_vocabulary") return mock(name, payload);
    const vocabulary = (await mock(name, payload)) as LocalVocabulary;
    return {
      ...vocabulary,
      rows: vocabulary.rows.map((row) => ({
        ...row,
        status: "mapped",
        canReset: row.rawTag !== "artist:spring",
      })),
    };
  });
  click(screen, "词库与规则");
  const table = within(
    await screen.findByRole("table", { name: "名称对照表" }),
  );
  expect(table.getByText("artist:spring").closest("tr")?.textContent).toContain(
    "在线对照",
  );
  expect(
    table.queryByRole("button", { name: "恢复默认 artist:spring" }),
  ).toBeNull();
  expect(
    table.getByRole("button", { name: "屏蔽 artist:spring" }),
  ).toBeTruthy();
  expect(
    table.getByRole("button", { name: "恢复默认 artist:haru" }),
  ).toBeTruthy();
});

test("已有 Tag 和别名使用分列表格，图文操作保留可访问名", async () => {
  openTagSettings();
  tags();
  const check = async (name: string, label: string, icon: string) => {
    const button = await screen.findByRole("button", { name });
    expect(
      button.closest(".tag-list-panel .tag-table > tbody > tr"),
    ).toBeTruthy();
    expect(button.textContent).toBe(label);
    expect(
      button
        .querySelector('svg[aria-hidden="true"]')
        ?.getAttribute("data-icon"),
    ).toBe(icon);
  };
  await check("名字 示例原作旧称", "名字", "edit");
  const headers = (name: string) =>
    within(screen.getByRole("table", { name }))
      .getAllByRole("columnheader")
      .map((cell) => cell.textContent);
  expect(headers("已有 Tag")).toEqual(["关联作品", "分类", "显示名称", "操作"]);
  const source = screen
    .getByRole("button", { name: "名字 示例原作旧称" })
    .closest("tr")!;
  expect(within(source).getByText("0 部").tagName).not.toBe("BUTTON");
  expect(within(source).getByText("示例原作旧称").tagName).toBe("STRONG");
  await check("合并到… 示例原作旧称", "合并到…", "arrow");
  await check("合并 示例原作旧称", "合并", "checkSharp");
  aliases();
  await check("编辑别名 示例原作旧称", "编辑", "edit");
  expect(headers("别名")).toEqual(["别名", "", "分类", "显示名称", "操作"]);
  const alias = screen.getByText("示例原作旧称").closest("tr")!;
  expect(
    within(alias)
      .getAllByRole("cell")
      .slice(0, 4)
      .map((cell) => cell.textContent),
  ).toEqual(["示例原作旧称", "→", "IP", "示例原作"]);
  await check("删除别名 示例原作旧称", "删除", "trash");
});

test("对照表按目标作品总数排序和跳转，返回恢复查找、分类、状态、排序、分页和滚动", async () => {
  const invoke = openTagSettings((mock) => async (name, payload) => {
    if (name !== "local_vocabulary") return mock(name, payload);
    const data = (await mock(name, payload)) as LocalVocabulary;
    const term = data.rows[0];
    return {
      ...data,
      rows: [
        { ...data.rows[2], workCount: 500 },
        {
          ...term,
          target: null,
          rawTag: "artist:unlinked",
          workCount: 900,
          status: "pending",
        },
        ...Array.from({ length: 58 }, (_, i) => ({
          ...term,
          rawTag: "artist:alias-" + (i + 1),
          workCount: 1,
        })),
      ],
    };
  });
  expect(document.querySelector(".brand .version")?.textContent).toBe(
    "v" + __APP_VERSION__,
  );
  click(screen, "词库与规则");
  const table = within(
    await screen.findByRole("table", { name: "名称对照表" }),
  );
  expect(table.getAllByRole("row")[1].textContent).toContain("3 部");
  click(screen, "加载更多");
  expect(
    table.getByText("待确定").closest("td")?.querySelector("button"),
  ).toBeNull();
  expect(
    table.getByText("0 部").closest("td")?.querySelector("button"),
  ).toBeNull();
  fireEvent.change(screen.getByLabelText("查找原名称或显示名称"), {
    target: { value: "alias-" },
  });
  fireEvent.change(screen.getByLabelText("筛选分类"), {
    target: { value: "author" },
  });
  fireEvent.change(screen.getByLabelText("筛选状态"), {
    target: { value: "known" },
  });
  click(table, "原名称");
  click(screen, "加载更多");
  const row = table.getByText("artist:alias-58").closest("tr")!;
  const area = row.closest(".tag-settings-page")!;
  area.scrollTop = 320;
  fireEvent.scroll(area);
  click(within(row), "3 部");
  await screen.findByRole("button", { name: "移除条件 包含 作者：示例作者" });
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("library_query", {
      args: expect.objectContaining({ includeTags: [1], text: null }),
    }),
  );
  click(screen, "← 返回 Tag 管理");
  const restored = await screen.findByText("artist:alias-58");
  expect(screen.getByLabelText("查找原名称或显示名称")).toHaveProperty(
    "value",
    "alias-",
  );
  expect(screen.getByLabelText("筛选分类")).toHaveProperty("value", "author");
  expect(screen.getByLabelText("筛选状态")).toHaveProperty("value", "known");
  expect(
    screen
      .getByRole("columnheader", { name: "原名称" })
      .getAttribute("aria-sort"),
  ).toBe("ascending");
  expect(restored.closest(".tag-settings-page")?.scrollTop).toBe(320);
});
