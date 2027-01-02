import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../../App";
import { commands } from "../../ipc";
import { createLibraryMock } from "../../mocks/libraryMock";

let life: AbortController;
afterEach(() => {
  cleanup();
  life.abort();
  clearMocks();
  localStorage.clear();
});

const button = (name: string) => screen.getByRole("button", { name });
const menuItem = (name: string) => screen.getByRole("menuitem", { name });
async function open(detail = false) {
  life = new AbortController();
  const mock = vi.fn(createLibraryMock(3, life.signal));
  mockIPC(mock, { shouldMockEvents: true });
  const status = await commands.localImportStatus();
  await commands.localImportSave({
    libraryUid: status.libraryUid,
    enabled: true,
    onScan: false,
    rules: { ...status.rules, content: "pending" },
    confirmAuto: false,
  });
  if (detail)
    await commands.workAddTag({
      workId: 2,
      namespace: "content",
      name: "日落",
    });
  render(<App />);
  fireEvent.click(button("资料库"));
  fireEvent.click(await screen.findByText("サンプル作品 00002"));
  if (detail)
    fireEvent.click(await screen.findByRole("button", { name: "进入详情页" }));
  fireEvent.click(await screen.findByRole("button", { name: /作品自带标签/u }));
  return (command: string) =>
    mock.mock.calls
      .filter(([name]) => name === command)
      .map(([, payload]) => payload);
}
const pt = {
  clientX: 601,
  clientY: 472,
  button: 0,
  bubbles: true,
  cancelable: true,
};
function down(node: HTMLElement) {
  return fireEvent(node, new MouseEvent("pointerdown", pt));
}
function hit(node: HTMLElement, detail = 1) {
  down(node);
  fireEvent.mouseDown(node, pt);
  fireEvent.pointerUp(node, pt);
  fireEvent.mouseUp(node, pt);
  return fireEvent.click(node, { ...pt, detail });
}

test.each(["识别为…", "屏蔽"])(
  "详情 %s 遮罩取消后连击不移除本作关系",
  async (name) => {
    const calls = await open(true);
    fireEvent.click(button("更多操作 · 旅行"));
    fireEvent.click(menuItem(name));
    const shade = await screen.findByRole("dialog", {
      name: /修改次级 Tag|本库永久屏蔽/u,
    });
    hit(shade);
    expect(shade.isConnected).toBe(false);
    const remove = button("删除 Tag 日落");
    expect(hit(remove)).toBe(false);
    expect(calls("work_remove_tag")).toHaveLength(0);
    expect(calls("reading_tags_submit")).toHaveLength(0);
    expect(calls("local_mapping_save")).toHaveLength(0);
    fireEvent.click(remove);
    await waitFor(() => expect(calls("work_remove_tag")).toHaveLength(1));
    await waitFor(() => expect(remove.isConnected).toBe(false));
  },
);

test("详情菜单挂在 body，选择设为常用后连击不移除背后的手动标签", async () => {
  const calls = await open(true);
  fireEvent.click(button("更多操作 · 旅行"));
  const choice = menuItem("设为常用");
  expect(choice.closest('[role="menu"]')?.parentElement).toBe(document.body);
  expect(hit(choice)).toBe(true);
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "添加 旅行" })).toBeNull(),
  );
  expect(hit(button("删除 Tag 日落"))).toBe(false);
  expect(calls("work_remove_tag")).toHaveLength(0);
  expect(calls("reading_tags_submit")).toEqual([
    {
      args: expect.objectContaining({
        workId: 2,
        action: {
          kind: "select",
          action: "addAndFavorite",
          ids: ["sample-旅行"],
        },
      }),
    },
  ]);
});

test.each([1, 2])(
  "摘要菜单外点被原生捕获，连击计数 %i 时不可采纳，重新激活可继续",
  async (detail) => {
    const calls = await open();
    const trigger = button("更多操作 · 旅行");
    fireEvent.keyDown(trigger, { key: "F10", shiftKey: true });
    expect(
      menuItem("添加到本作").closest("dialog")?.getAttribute("aria-label"),
    ).toBe("作品摘要");
    const other = button("添加 示例主题");
    expect(down(other)).toBe(false);
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent(other, new MouseEvent("pointerup", pt));
    expect(fireEvent.click(other, { ...pt, detail: 1 })).toBe(false);
    expect(hit(other, detail)).toBe(false);
    expect(calls("reading_tags_submit")).toHaveLength(0);
    fireEvent.click(other);
    await waitFor(() => expect(other.isConnected).toBe(false));
    expect(calls("reading_tags_submit")).toHaveLength(1);
  },
);

test("菜单外点后重排，换节点释放和紧接的再次激活均不能写入，取消的按下不串用", async () => {
  const calls = await open();
  const more = button("更多操作 · 旅行");
  fireEvent.click(more);
  expect(down(button("添加 旅行"))).toBe(false);
  const other = button("添加 露营");
  fireEvent(other, new MouseEvent("pointerup", pt));
  expect(fireEvent.click(other, { ...pt, detail: 1 })).toBe(false);
  expect(hit(other)).toBe(false);
  expect(calls("reading_tags_submit")).toHaveLength(0);
  fireEvent.click(more);
  expect(down(other)).toBe(false);
  fireEvent.pointerCancel(other);
  expect(hit(other)).toBe(true);
  await waitFor(() => expect(other.isConnected).toBe(false));
  expect(calls("reading_tags_submit")).toHaveLength(1);
});

test("菜单已在按下时关闭，重排使浏览器不派发 click，仍按松开位置核对下一击", async () => {
  const calls = await open();
  fireEvent.click(button("更多操作 · 旅行"));
  expect(down(button("添加 旅行"))).toBe(false);
  const next = button("添加 露营");
  fireEvent(
    next,
    new MouseEvent("pointerup", { ...pt, clientX: pt.clientX - 9 }),
  );
  expect(hit(next)).toBe(false);
  expect(calls("reading_tags_submit")).toHaveLength(0);
});

test("摘要关闭按钮保留首次回车，拒绝上一次添加后仍按住的回车", async () => {
  await open();
  const close = button("关闭摘要");
  close.focus();
  expect(fireEvent.keyDown(close, { key: "Enter", repeat: true })).toBe(false);
  expect(fireEvent.keyDown(close, { key: "Enter", repeat: false })).toBe(true);
  fireEvent.click(close);
  expect(close.isConnected).toBe(false);
});

test("直接添加后重挂不误加下一项，独立操作正常", async () => {
  const calls = await open();
  const first = button("添加 旅行");
  hit(first);
  await waitFor(() => expect(first.isConnected).toBe(false));
  const next = button("添加 露营");
  expect(hit(next)).toBe(false);
  expect(calls("reading_tags_submit")).toHaveLength(1);
  fireEvent.click(next);
  await waitFor(() => expect(next.isConnected).toBe(false));
  expect(calls("reading_tags_submit")).toHaveLength(2);
});

test.each(["Tab", "Shift+Tab", "输入", "辅助激活"])(
  "菜单消费外点后按住并%s，松开或紧随的连击不改评分",
  async (intent) => {
    const calls = await open(intent === "输入");
    fireEvent.click(button("更多操作 · 旅行"));
    const rating = button("4 颗心");
    expect(down(rating)).toBe(false);
    const focus = button("添加 旅行");
    if (intent === "输入") {
      const input = screen.getByRole("combobox", { name: "Tag 名称" });
      fireEvent.input(input, { target: { value: "a" } });
    } else if (intent === "辅助激活") {
      fireEvent.click(focus);
      await waitFor(() => expect(focus.isConnected).toBe(false));
    } else {
      fireEvent.keyDown(focus, {
        key: "Tab",
        shiftKey: intent === "Shift+Tab",
      });
    }
    fireEvent(rating, new MouseEvent("pointerup", pt));
    expect(fireEvent.click(rating, { ...pt, detail: 1 })).toBe(false);
    expect(hit(rating)).toBe(false);
    expect(calls("work_set_rating")).toHaveLength(0);
    expect(calls("reading_tags_submit")).toHaveLength(
      intent === "辅助激活" ? 1 : 0,
    );
    fireEvent.keyDown(button("添加 露营"), { key: "Tab" });
    expect(hit(rating)).toBe(true);
    await waitFor(() => expect(calls("work_set_rating")).toHaveLength(1));
  },
);

test("关闭屏蔽后第二击按住期间切焦，松开无 click 也不能放行第三击", async () => {
  const calls = await open();
  fireEvent.click(button("更多操作 · 旅行"));
  fireEvent.click(menuItem("屏蔽"));
  hit(await screen.findByRole("dialog", { name: /本库永久屏蔽/u }));
  const rating = button("4 颗心");
  down(rating);
  fireEvent.keyDown(button("添加 旅行"), { key: "Tab" });
  fireEvent(rating, new MouseEvent("pointerup", pt));
  expect(hit(rating)).toBe(false);
  expect(calls("work_set_rating")).toHaveLength(0);
  expect(calls("reading_tags_submit")).toHaveLength(0);
});

test.each(["空稿", "改回原名", "改前缀", "改分类", "Enter 后新稿"])(
  "详情直接按住添加后%s，旧释放不能提交手动标签",
  async (intent) => {
    const calls = await open(true);
    const before = calls("work_add_tag").length;
    const input = screen.getByRole("combobox", { name: "Tag 名称" });
    const add = button("新建 Tag");
    const edit = (value: string) =>
      fireEvent.input(input, { target: { value } });
    if (intent !== "空稿") edit(intent === "Enter 后新稿" ? "个人:待" : "山岚");
    if (intent === "Enter 后新稿") {
      await screen.findByRole("option", { name: /待读 · 个人/u });
      fireEvent.keyDown(input, { key: "ArrowDown" });
    }
    expect(add).toHaveProperty("disabled", intent === "空稿");
    down(add);
    if (intent === "改分类") {
      fireEvent.change(screen.getByLabelText("Tag 命名空间"), {
        target: { value: "content" },
      });
    } else {
      if (intent === "Enter 后新稿") {
        fireEvent.keyDown(input, { key: "Enter" });
        await waitFor(() => expect(input).toHaveProperty("value", ""));
      }
      edit(intent === "改前缀" ? "语言：暮色" : "暮色");
      if (intent === "改回原名") edit("山岚");
    }
    expect(add).toHaveProperty("disabled", false);
    fireEvent(add, new MouseEvent("pointerup", pt));
    fireEvent.mouseDown(add, pt);
    fireEvent.mouseUp(add, pt);
    expect(fireEvent.click(add, { ...pt, detail: 1 })).toBe(false);
    const prior = intent === "Enter 后新稿" ? 1 : 0;
    expect(calls("work_add_existing_tag")).toHaveLength(prior);
    expect(calls("work_add_tag")).toHaveLength(before);
    expect(hit(add)).toBe(true);
    if (!["改分类", "改前缀"].includes(intent))
      fireEvent.change(screen.getByLabelText("新建分类"), {
        target: { value: "personal" },
      });
    await waitFor(() =>
      expect(screen.getByRole("button", { name: /确认新建/u })).toHaveProperty(
        "disabled",
        false,
      ),
    );
    fireEvent.click(screen.getByRole("button", { name: /确认新建/u }));
    await waitFor(() => expect(calls("work_add_tag")).toHaveLength(before + 1));
    expect(calls("work_add_tag").at(-1)).toEqual({
      args: {
        workId: 2,
        namespace:
          intent === "改分类"
            ? "content"
            : intent === "改前缀"
              ? "language"
              : "personal",
        name: ["改分类", "改回原名"].includes(intent) ? "山岚" : "暮色",
      },
    });
    await waitFor(() => expect(input).toHaveProperty("value", ""));
  },
);

test.each(["ArrowDown", "ArrowUp"])(
  "按住添加时组合输入不提交，%s 选择候选后回车只加该候选",
  async (key) => {
    const calls = await open(true);
    const before = calls("work_add_tag").length;
    const input = screen.getByRole("combobox", { name: "Tag 名称" });
    fireEvent.focus(input);
    fireEvent.input(input, { target: { value: "个人:待" } });
    await screen.findByRole("option", { name: /待读 · 个人/u });
    const add = button("新建 Tag");
    down(add);
    fireEvent.keyDown(input, { key: "Enter", isComposing: true, keyCode: 229 });
    expect(fireEvent.keyDown(input, { key: " ", repeat: true })).toBe(true);
    expect(calls("work_add_tag")).toHaveLength(before);
    fireEvent.keyDown(input, { key });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(input).toHaveProperty("value", ""));
    fireEvent.input(input, { target: { value: "另一次 选择" } });
    fireEvent(add, new MouseEvent("pointerup", pt));
    fireEvent.mouseDown(add, pt);
    fireEvent.mouseUp(add, pt);
    expect(fireEvent.click(add, { ...pt, detail: 1 })).toBe(false);
    expect(calls("work_add_tag")).toHaveLength(before);
    expect(calls("work_add_existing_tag")).toEqual([
      {
        args: {
          workId: 2,
          selection: {
            tagId: expect.any(Number),
            namespace: "personal",
            name: "待读",
            token: expect.stringMatching(/.+/u),
          },
        },
      },
    ]);
    expect(input).toHaveProperty("value", "另一次 选择");
  },
);
