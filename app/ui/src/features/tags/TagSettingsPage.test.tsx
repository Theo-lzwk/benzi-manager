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
import type { TagsUsageArgs } from "../../ipc";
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
  fireEvent.click(screen.getByRole("button", { name: "Tag 设置" }));
  return invoke;
}

function click(
  container: ReturnType<typeof within> | typeof screen,
  name: string,
) {
  fireEvent.click(container.getByRole("button", { name }));
}

test.each([true, false])(
  "打开自动接受时询问现有建议，用户选择接受：%s",
  async (accept) => {
    const invoke = openTagSettings();
    const auto = await screen.findByRole("switch", { name: "内容" });
    expect(auto.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(auto);
    const dialog = within(
      await screen.findByRole("dialog", { name: "内容的待确认建议" }),
    );
    expect(dialog.getByText("同时接受现有的 2 条吗？")).toBeTruthy();
    expect(auto.getAttribute("aria-checked")).toBe("true");
    expect(invoke).toHaveBeenCalledWith("settings_set", {
      args: expect.objectContaining({
        suggestAutoAccept: ["content"],
        thumbSize: 360,
      }),
    });
    const calls = () =>
      invoke.mock.calls.filter(([name]) => name === "suggestions_accept_where");
    expect(calls()).toHaveLength(0);
    click(dialog, accept ? "接受" : "取消");
    if (accept) {
      await waitFor(() =>
        expect(calls()).toEqual([
          [
            "suggestions_accept_where",
            { args: { namespace: "content", highOnly: false } },
          ],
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
  expect(remove.closest("li")?.textContent).toContain("忽略");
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
  const row = (await screen.findByText("可以合并到 示例原作")).closest("li")!;
  click(within(row), "合并 示例原作旧称");
  const dialog = within(
    await screen.findByRole("dialog", { name: "合并 Tag" }),
  );
  expect(
    dialog.getByText(
      "把「示例原作旧称」（0 件作品）合并到「示例原作」？这一步不能撤销。",
    ),
  ).toBeTruthy();
  expect(invoke.mock.calls.some(([name]) => name === "tags_merge")).toBe(false);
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
  expect(invoke.mock.calls.filter(([name]) => name === "tags_merge")).toEqual([
    ["tags_merge", { args: { fromTagId: 1001, toTagId: 1002 } }],
  ]);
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
  await screen.findByText("可以合并到 示例原作");
  fireEvent.change(screen.getByRole("combobox", { name: "命名空间" }), {
    target: { value: "ip" },
  });
  fireEvent.change(screen.getByRole("searchbox", { name: "搜索 Tag" }), {
    target: { value: "示例" },
  });
  await screen.findByText("IP：合成首页");
  click(screen, "加载更多");
  await screen.findByText("IP：合成次页");
  expect(screen.getByText("IP：合成首页")).toBeTruthy();
  expect(invoke).toHaveBeenCalledWith("tags_usage", {
    args: { namespace: "ip", query: "示例", cursor: 7, limit: 50 },
  });
});

test("合并建议缺少目标命名空间时先选择目标", async () => {
  const invoke = openTagSettings(
    (mock) => (name, payload) =>
      name === "tag_aliases_list" ? [] : mock(name, payload),
  );
  await screen.findByText("还没有别名");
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
  expect(invoke.mock.calls.some(([name]) => name === "tags_merge")).toBe(false);
});

test("改成同命名空间已有标签名时先确认，普通改名后刷新旧名别名", async () => {
  const invoke = openTagSettings();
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
  expect(invoke.mock.calls.some(([name]) => name === "tags_rename")).toBe(
    false,
  );
  click(confirm, "取消");
  enterName("合成新原作");
  click(editor(), "保存");
  await screen.findByRole("button", { name: "名字 合成新原作" });
  expect(invoke).toHaveBeenCalledWith("tags_rename", {
    args: { tagId: 1001, name: "合成新原作" },
  });
  const alias = await screen.findByRole("button", {
    name: "编辑别名 示例原作旧称",
  });
  await waitFor(() =>
    expect(alias.closest("li")?.textContent).toContain("IP：合成新原作"),
  );

  click(screen, "名字 合成新原作");
  enterName("示例原作");
  click(editor(), "保存");
  click(
    within(await screen.findByRole("dialog", { name: "合并 Tag" })),
    "合并",
  );
  await waitFor(() =>
    expect(invoke.mock.calls.filter(([name]) => name === "tags_merge")).toEqual(
      [["tags_merge", { args: { fromTagId: 1001, toTagId: 1002 } }]],
    ),
  );
  expect(
    invoke.mock.calls.filter(([name]) => name === "tags_rename"),
  ).toHaveLength(1);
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
  const open = await screen.findByRole("button", { name: "名字 示例原作" });
  expect(open.closest("li")?.textContent).toContain("示例原作旧称");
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
  expect(invoke).toHaveBeenCalledWith("tags_rename", {
    args: { tagId: 1002, name: "粥" },
  });
  fireEvent.change(screen.getByRole("searchbox", { name: "搜索 Tag" }), {
    target: { value: "示例原作" },
  });
  await screen.findByText("IP：粥");
  expect(invoke).toHaveBeenCalledWith("tags_usage", {
    args: { namespace: null, query: "示例原作", cursor: null, limit: 50 },
  });
  expect(screen.queryByText("作者：示例作者")).toBeNull();
});

test("已有标签作品数链接切回资料库并仅筛选该标签", async () => {
  localStorage.setItem(
    "benzi.ui.libraryQuery",
    JSON.stringify({ text: "先前搜索", formats: ["zip"] }),
  );
  const invoke = openTagSettings();
  const row = (await screen.findByText("作者：示例作者")).closest("li")!;
  click(within(row), "3 件作品 →");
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
