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
import { createLibraryMock } from "../../mocks/libraryMock";

let lifetime: AbortController;
afterEach(() => {
  lifetime.abort();
  cleanup();
  clearMocks();
  localStorage.clear();
});

const work = (id: number) => document.getElementById("work-" + id)!;
const input = () => screen.getByLabelText("Tag 名称");
const open = () => screen.getByRole("button", { name: "批量加 Tag" });
const point = { bubbles: true, cancelable: true, clientX: 150, clientY: 240 };

function pointer(element: Element, type: string, x = 150) {
  fireEvent(element, new MouseEvent(type, { ...point, clientX: x }));
}
function tap(element: Element, detail = 1, x = 150) {
  const at = { ...point, clientX: x, detail };
  pointer(element, "pointerdown", x);
  fireEvent.mouseDown(element, at);
  pointer(element, "pointerup", x);
  fireEvent.mouseUp(element, at);
  return fireEvent.click(element, at);
}
async function confirmNew() {
  fireEvent.click(screen.getByLabelText("新建 Tag"));
  fireEvent.change(screen.getByLabelText("新建分类"), {
    target: { value: "personal" },
  });
  await waitFor(() =>
    expect(screen.getByRole("button", { name: /确认新建/u })).toHaveProperty(
      "disabled",
      false,
    ),
  );
  return screen.getByRole("button", { name: /确认新建/u });
}
async function setup(list = false) {
  lifetime = new AbortController();
  const mock = createLibraryMock(80, lifetime.signal);
  const invoke = vi.fn(mock);
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  if (list) fireEvent.click(screen.getByRole("button", { name: "文字列表" }));
  await waitFor(() => expect(work(3)?.textContent).toContain("00003"));
  for (const id of [1, 2]) fireEvent.click(work(id), { ctrlKey: true });
  fireEvent.click(open());
  fireEvent.input(input(), { target: { value: "远山" } });
  const writes = () =>
    invoke.mock.calls
      .filter(([name]) => name === "works_add_tag")
      .map(([, args]) => args);
  return { add: screen.getByLabelText("新建 Tag"), writes };
}

const original = () => {
  expect([1, 2, 3].map((id) => work(id).getAttribute("aria-selected"))).toEqual(
    ["true", "true", "false"],
  );
  expect(screen.queryByRole("group", { name: "快捷评分" })).toBeNull();
};

test.each(["触控移位", "鼠标拖出", "拖到同层其它菜单"])(
  "%s，旧释放留稿，下一次明确提交仍只写原两部",
  async (kind) => {
    const { add, writes } = await setup();
    pointer(add, "pointerdown");
    if (kind !== "触控移位") fireEvent.mouseDown(add, point);
    fireEvent.input(input(), { target: { value: "改稿" } });
    const target =
      kind === "拖到同层其它菜单"
        ? screen.getByLabelText("批量设评分")
        : work(3);
    pointer(kind === "触控移位" ? add : target, "pointerup");
    if (kind === "触控移位")
      expect(fireEvent.mouseDown(target, point)).toBe(false);
    fireEvent.mouseUp(target, point);
    fireEvent.click(kind === "鼠标拖出" ? add.closest("section")! : target, {
      ...point,
      detail: 1,
    });
    original();
    expect(writes()).toEqual([]);
    expect(input()).toHaveProperty("value", "改稿");
    fireEvent.keyDown(input(), { key: "Enter" });
    expect(writes()).toEqual([]);
    fireEvent.click(await confirmNew());
    await waitFor(() => expect(add.isConnected).toBe(false));
    expect(writes()).toEqual([
      { args: { workIds: [1, 2], namespace: "personal", name: "改稿" } },
    ]);
  },
);

test.each(["封面墙", "文字列表", "快捷评分"])(
  "提交后%s不接收连续第二、三击，异处独立选择有效",
  async (kind) => {
    const { add, writes } = await setup(kind === "文字列表");
    tap(await confirmNew());
    await waitFor(() => expect(add.isConnected).toBe(false));
    const target =
      kind === "快捷评分" ? work(3).querySelector(".quick-trigger")! : work(3);
    for (const count of [1, 3]) {
      tap(target, count);
      original();
    }
    tap(work(3), 1, 450);
    expect(work(3).getAttribute("aria-selected")).toBe("true");
    expect(writes()).toEqual([
      { args: { workIds: [1, 2], namespace: "personal", name: "远山" } },
    ]);
  },
);

test("兼容鼠标按到空白、同层输入框或其它菜单，保留焦点和草稿，新外点仍可取消", async () => {
  const { add, writes } = await setup();
  for (const target of [
    add.closest("section")!,
    input(),
    screen.getByLabelText("批量设评分"),
  ]) {
    pointer(add, "pointerdown");
    pointer(add, "pointerup");
    expect(fireEvent.mouseDown(target, point)).toBe(false);
    fireEvent.mouseUp(target, point);
    expect(fireEvent.click(target, { ...point, detail: 1 })).toBe(false);
    expect(document.activeElement).toBe(input());
    expect(input()).toHaveProperty("value", "远山");
    original();
  }
  tap(work(3));
  expect(add.isConnected).toBe(false);
  original();
  tap(work(3));
  expect(work(3).getAttribute("aria-selected")).toBe("true");
  expect(writes()).toEqual([]);
});

test("指针取消后可直接切换菜单，下一次点击快捷评分正常", async () => {
  const { add, writes } = await setup();
  pointer(add, "pointerdown");
  pointer(add, "pointercancel");
  tap(screen.getByLabelText("批量设评分"));
  const rating = screen.getByRole("dialog", { name: "批量设评分" });
  expect(add.isConnected).toBe(false);
  fireEvent.keyDown(rating, { key: "Escape" });
  tap(work(3).querySelector(".quick-trigger")!);
  expect(screen.getByRole("group", { name: "快捷评分" })).toBeTruthy();
  expect(work(3).getAttribute("aria-selected")).toBe("false");
  expect(writes()).toEqual([]);
});

test("提交后还焦不吃新回车，也不因旧回车连发重开", async () => {
  const { add, writes } = await setup();
  fireEvent.keyDown(input(), { key: "Enter" });
  expect(writes()).toEqual([]);
  fireEvent.click(await confirmNew());
  await waitFor(() => expect(add.isConnected).toBe(false));
  expect(document.activeElement).toBe(open());
  expect(fireEvent.keyDown(open(), { key: "Enter", repeat: true })).toBe(false);
  expect(fireEvent.keyDown(open(), { key: "Enter" })).toBe(true);
  fireEvent.click(open());
  expect(input()).toHaveProperty("value", "");
  expect(writes()).toHaveLength(1);
});
