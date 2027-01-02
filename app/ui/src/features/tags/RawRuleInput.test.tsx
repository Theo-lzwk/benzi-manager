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
import { sampleLibrary } from "../../mocks/desktop";
import { createLibraryMock } from "../../mocks/libraryMock";
import { useWorkTagInputGuard } from "../readingTags/ReadingTagsPanel";
import { LocalImportPanel } from "./LocalImportPanel";
import { invalidatePreview } from "./PreviewSession";
import { ReadingMapping } from "./ReadingMapping";
import { rulePreference } from "./RuleConfirm";

const { libraryUid } = sampleLibrary;
let lifetime: AbortController;
const denied = {
  code: "permission_denied",
  message: "合成拒绝",
  detail: null,
  retryable: false,
};

function start(before?: (name: string) => Promise<void>) {
  lifetime = new AbortController();
  const mock = createLibraryMock(3, lifetime.signal);
  const invoke = vi.fn<ReturnType<typeof createLibraryMock>>(
    async (name, payload) => {
      await before?.(name);
      const result = await mock(name, payload);
      return name === "local_import_status"
        ? { ...(result as object), enabled: true }
        : result;
    },
  );
  mockIPC(invoke, { shouldMockEvents: true });
  return (name: string) =>
    invoke.mock.calls
      .filter(([cmd]) => cmd === name)
      .map(([, request]) => request);
}

afterEach(() => {
  cleanup();
  lifetime.abort();
  clearMocks();
  invalidatePreview();
  localStorage.clear();
});

function gate() {
  let release!: () => void;
  const promise = new Promise<void>((done) => {
    release = done;
  });
  return { promise, release };
}
function remember(kind: "map" | "block" | "clear") {
  localStorage.setItem(rulePreference(libraryUid, kind, []).key, "true");
}
function button(name: string) {
  return screen.getByRole("button", { name });
}
function change(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}
const pt = { clientX: 490, clientY: 220, detail: 1 };
function point(node: HTMLElement, detail = 1) {
  const event = { ...pt, detail };
  fireEvent.mouseDown(node, event);
  fireEvent.mouseUp(node, event);
  return fireEvent.click(node, event);
}
async function preview() {
  render(
    <LocalImportPanel
      selected={[]}
      records={false}
      revision={0}
      changed={vi.fn()}
    />,
  );
  fireEvent.click(await screen.findByRole("button", { name: "检查并预览" }));
  await screen.findByRole("button", { name: "关闭预览" });
}

test.each(["block", "clear"] as const)(
  "按处理方式筛选后 %s 导致换行，同点连击不改下一词",
  async (kind) => {
    remember(kind);
    const calls = start();
    await preview();
    const clear = kind === "clear";
    if (clear) {
      fireEvent.click(button("批量屏蔽"));
      fireEvent.click(button("确认屏蔽"));
      await screen.findByRole("button", { name: "取消屏蔽 artist:azure" });
    }
    change("筛选处理方式", clear ? "blocked" : "pending");
    const action = clear ? "取消屏蔽 " : "屏蔽 ";
    const first = button(action + "artist:azure");
    const second = button(action + "group:crescent");
    const revision = Number(clear);
    point(first);
    await waitFor(() => expect(first.isConnected).toBe(false));
    expect(second).toHaveProperty("disabled", false);
    expect(point(second)).toBe(false);
    expect(calls("local_mapping_save").slice(revision)).toEqual([
      {
        args: {
          libraryUid,
          revision,
          cancelBatchIds: [],
          changes: [
            {
              rawTag: "artist:azure",
              action: kind,
              name: null,
              namespace: null,
            },
          ],
        },
      },
    ]);
    expect(calls("local_import_recalculate")).toHaveLength(revision + 1);
    expect(calls("local_import_execute")).toHaveLength(0);
    fireEvent.click(second);
    await waitFor(() => expect(second.isConnected).toBe(false));
    expect(calls("local_mapping_save")).toHaveLength(revision + 2);
  },
);

test.each(["分类规则", "导入抽样作品"])(
  "%s 遮罩取消不误触筛选后的单词批量屏蔽",
  async (title) => {
    remember("block");
    const calls = start();
    await preview();
    change("筛选原词", "crescent");
    const rules = title === "分类规则";
    fireEvent.click(
      screen.getByRole("button", { name: rules ? "分类规则" : /仅导入样本/u }),
    );
    const shade = screen.getByRole("dialog", {
      name: rules ? "自动打 Tag 规则" : title,
    });
    point(shade);
    expect(shade.isConnected).toBe(false);
    expect(point(button("批量屏蔽"))).toBe(false);
    expect(calls("local_mapping_save")).toHaveLength(0);
    expect(calls("local_import_recalculate")).toHaveLength(0);
    expect(calls("local_import_execute")).toHaveLength(0);
    fireEvent.click(button("批量屏蔽"));
    await screen.findByRole("button", { name: "取消屏蔽 group:crescent" });
    expect(calls("local_mapping_save")).toHaveLength(1);
  },
);

test("重算禁用时按住同一行，松开不补写", async () => {
  const hold = gate();
  remember("block");
  const calls = start(async (name) => {
    if (name === "local_import_recalculate") await hold.promise;
  });
  await preview();
  fireEvent.click(button("屏蔽 artist:azure"));
  const next = button("屏蔽 group:crescent");
  await waitFor(() =>
    expect(calls("local_import_recalculate")).toHaveLength(1),
  );
  expect(next).toHaveProperty("disabled", true);
  fireEvent.pointerDown(next, { ...pt, pointerType: "touch" });
  hold.release();
  await waitFor(() => expect(next).toHaveProperty("disabled", false));
  fireEvent.pointerUp(next, { ...pt, pointerType: "touch" });
  expect(point(next)).toBe(false);
  expect(calls("local_mapping_save")).toHaveLength(1);
  expect(point(next)).toBe(true);
  await screen.findByRole("button", { name: "取消屏蔽 group:crescent" });
  expect(calls("local_mapping_save")).toHaveLength(2);
});

test.each(["屏蔽 artist:azure", "批量屏蔽"])(
  "%s 仅一词免确认，首笔拒绝不自动重试",
  async (name) => {
    remember("block");
    let first = true;
    const calls = start(async (cmd) => {
      if (cmd === "local_mapping_save" && first) {
        first = false;
        throw denied;
      }
    });
    await preview();
    change("筛选原词", "azure");
    const save = button(name);
    point(save);
    await waitFor(() => expect(save).toHaveProperty("disabled", false));
    expect(point(save, 2)).toBe(false);
    expect(calls("local_mapping_save")).toHaveLength(1);
    expect(calls("local_import_recalculate")).toHaveLength(0);
    fireEvent.click(save);
    await screen.findByRole("button", { name: "取消屏蔽 artist:azure" });
    expect(calls("local_mapping_save")).toHaveLength(2);
    expect(calls("local_import_recalculate")).toHaveLength(1);
    expect(calls("local_import_execute")).toHaveLength(0);
  },
);

test("增加次级 Tag 拒绝，原按钮连击不重发，重新输入后可独立保存", async () => {
  remember("map");
  let first = true;
  const calls = start(async (cmd) => {
    if (cmd === "local_mapping_save" && first) {
      first = false;
      throw denied;
    }
  });
  render(<App />);
  fireEvent.click(button("Tag 管理"));
  fireEvent.click(button("词库与规则"));
  fireEvent.click(button("更多规则"));
  fireEvent.click(button("次级 Tag"));
  fireEvent.click(await screen.findByRole("button", { name: "增加次级 Tag" }));
  change("原词", "experiment:morning");
  change("请选择分类", "content");
  change("Tag 名称", "晨光");
  const save = button("保存次级 Tag");
  const reads = calls("local_vocabulary").length;
  point(save);
  await waitFor(() =>
    expect(calls("local_vocabulary")).toHaveLength(reads + 1),
  );
  expect(save).toHaveProperty("disabled", false);
  expect(point(save, 2)).toBe(false);
  expect(calls("local_mapping_save")).toHaveLength(1);
  fireEvent.input(screen.getByLabelText("Tag 名称"), {
    target: { value: "晨曦" },
  });
  expect(point(save)).toBe(true);
  await screen.findByText("experiment:morning");
  expect(calls("local_mapping_save")).toHaveLength(2);
});

test("作品内免确认对照拒绝后，保护跨越关闭按钮和重挂编辑器，保留草稿", async () => {
  remember("map");
  const hold = gate();
  let waiting = false;
  const calls = start(async (cmd) => {
    if (cmd === "local_mapping_save" && !waiting) {
      waiting = true;
      throw denied;
    }
    if (cmd === "local_vocabulary" && waiting) await hold.promise;
  });
  const close = vi.fn(),
    changed = vi.fn();
  function Host() {
    const { guard } = useWorkTagInputGuard();
    return (
      <div {...guard}>
        <div data-tag-actions>
          <ReadingMapping
            rawTag="experiment:noon"
            close={close}
            changed={changed}
          />
        </div>
      </div>
    );
  }
  render(<Host />);
  await screen.findByLabelText("请选择分类");
  change("请选择分类", "content");
  change("Tag 名称", "午后");
  const initial = button("保存次级 Tag");
  point(initial);
  const cancel = await screen.findByRole("button", { name: "关闭" });
  expect(point(cancel, 2)).toBe(false);
  expect(close).not.toHaveBeenCalled();
  hold.release();
  const next = await screen.findByRole("button", { name: "保存次级 Tag" });
  expect(next).not.toBe(initial);
  expect(screen.getByLabelText("Tag 名称")).toHaveProperty("value", "午后");
  expect(point(next, 3)).toBe(false);
  expect(calls("local_mapping_save")).toHaveLength(1);
  expect(fireEvent.keyDown(next, { key: "Enter", repeat: true })).toBe(false);
  fireEvent.click(next);
  await waitFor(() => expect(changed).toHaveBeenCalledTimes(1));
  expect(calls("local_mapping_save")).toHaveLength(2);
  expect(calls("reading_tags_submit")).toHaveLength(0);
});

test("沿用旧版单条操作免确认偏好键", () => {
  expect(
    rulePreference(libraryUid, "map", []).key.endsWith(".map.记住对照"),
  ).toBe(true);
});

test("批量改分类与保存次级 Tag 分开确认，只有单词免确认分类阻止按键重复", async () => {
  remember("map");
  const calls = start();
  await preview();
  change("筛选原词", "azure");
  const category = screen.getByLabelText("批量改分类");
  const repeat = (key: string) =>
    fireEvent.keyDown(category, { key, repeat: true });
  expect(repeat("ArrowDown")).toBe(true);
  change("批量改分类", "content");
  fireEvent.click(screen.getByLabelText(/不再提醒/));
  fireEvent.click(button("确认修改分类"));
  await screen.findByText(/已记住规则/);
  for (const key of [
    "ArrowDown",
    "ArrowLeft",
    "PageUp",
    "PageDown",
    "Home",
    "End",
    "作",
  ]) {
    expect(repeat(key)).toBe(false);
    expect(fireEvent.keyDown(category, { key, repeat: false })).toBe(true);
  }
  expect(repeat("Tab")).toBe(true);
  expect(
    fireEvent.keyDown(category, { key: "作", repeat: true, isComposing: true }),
  ).toBe(true);
  expect(
    fireEvent.keyDown(screen.getByLabelText("筛选处理方式"), {
      key: "ArrowDown",
      repeat: true,
    }),
  ).toBe(true);
  change("批量改分类", "author");
  await waitFor(() =>
    expect(calls("local_import_recalculate")).toHaveLength(2),
  );
  change("筛选原词", "");
  expect(repeat("ArrowDown")).toBe(true);
  change("批量改分类", "author");
  expect(screen.getByText("确认修改分类")).toBeTruthy();
  expect(screen.queryByLabelText(/不再提醒/)).toBeNull();
  fireEvent.click(button("取消"));
  expect(calls("local_mapping_save")).toHaveLength(2);
  expect(calls("local_import_execute")).toHaveLength(0);
});

test.each(["遮罩", "空白", "按钮"])(
  "预览%s触下后取消，兼容鼠标事件不能改变本地元数据设置",
  async (source) => {
    const calls = start();
    await preview();
    const dialog = screen.getByRole("dialog", { name: "抽样预览" });
    const target =
      source === "遮罩"
        ? dialog
        : source === "按钮"
          ? button("关闭预览")
          : dialog.querySelector(".import-body")!;
    fireEvent.pointerDown(target, { ...pt, pointerType: "touch" });
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(dialog.isConnected).toBe(false);
    const toggle = screen.getByLabelText("启用本地元数据");
    fireEvent.pointerUp(toggle, { ...pt, pointerType: "touch" });
    // 兼容 mousedown 仍属本次触控，即使松开后又有独立的键盘输入。
    fireEvent.keyDown(toggle, { key: "Tab" });
    expect(point(toggle)).toBe(false);
    expect(calls("local_import_save")).toHaveLength(0);
    expect(calls("local_mapping_save")).toHaveLength(0);
    expect(calls("local_import_execute")).toHaveLength(0);
    fireEvent.pointerDown(toggle, pt);
    fireEvent.pointerUp(toggle, pt);
    expect(point(toggle)).toBe(true);
    await waitFor(() => expect(calls("local_import_save")).toHaveLength(1));
  },
);

test("按住批量屏蔽后修改筛选，原按钮不能套用到新的单词，独立点击仍有效", async () => {
  remember("block");
  const calls = start();
  await preview();
  change("筛选原词", "azure");
  const bulk = button("批量屏蔽");
  fireEvent.pointerDown(bulk, { ...pt, pointerType: "touch" });
  fireEvent.input(screen.getByLabelText("筛选原词"), {
    target: { value: "crescent" },
  });
  expect(
    screen.queryByRole("button", { name: "屏蔽 artist:azure" }),
  ).toBeNull();
  expect(button("批量屏蔽")).toBe(bulk);
  fireEvent.pointerUp(bulk, { ...pt, pointerType: "touch" });
  expect(point(bulk)).toBe(false);
  expect(calls("local_mapping_save")).toHaveLength(0);
  expect(calls("local_import_recalculate")).toHaveLength(0);
  fireEvent.pointerDown(bulk, pt);
  fireEvent.pointerUp(bulk, pt);
  expect(point(bulk)).toBe(true);
  await screen.findByRole("button", { name: "取消屏蔽 group:crescent" });
  expect(calls("local_mapping_save")).toEqual([
    {
      args: {
        libraryUid,
        revision: 0,
        cancelBatchIds: [],
        changes: [
          {
            rawTag: "group:crescent",
            action: "block",
            name: null,
            namespace: null,
          },
        ],
      },
    },
  ]);
  expect(calls("local_import_recalculate")).toHaveLength(1);
  expect(calls("local_import_execute")).toHaveLength(0);
});
