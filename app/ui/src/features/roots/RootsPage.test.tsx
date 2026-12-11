import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { displayDate } from "../../components/displays";
import type { IpcError } from "../../ipc";
import { FeedbackContext } from "../../state/feedback";
import { RootsPage } from "./RootsPage";

const path = "Z:\\" + "合成路径\\".repeat(60) + "合成根目录";
const root = { id: 1, displayName: "合成根目录" };

function renderRoots(report = vi.fn()) {
  const reload = vi.fn();
  render(
    <FeedbackContext.Provider
      value={{ report, notify: () => {}, mountToasts: () => () => {} }}
    >
      <RootsPage
        roots={[]}
        scanning={new Set()}
        reload={reload}
        removed={() => {}}
      />
    </FeedbackContext.Provider>,
  );
  return reload;
}

afterEach(() => {
  cleanup();
  clearMocks();
});

test.each(["添加你的第一个资料库文件夹", "浏览…"])(
  "点「%s」选文件夹后直接添加",
  async (name) => {
    const invoke = vi.fn((command: string) => {
      if (command === "plugin:dialog|open") return path;
      if (command === "roots_add") return root;
      throw new Error(command);
    });
    mockIPC(invoke);
    const reload = renderRoots();
    await act(async () =>
      fireEvent.click(screen.getByRole("button", { name })),
    );
    expect(invoke.mock.calls.map(([command]) => command)).toEqual([
      "plugin:dialog|open",
      "roots_add",
    ]);
    expect(invoke).toHaveBeenCalledWith("plugin:dialog|open", {
      options: { directory: true, multiple: false },
    });
    expect(invoke).toHaveBeenCalledWith("roots_add", { args: { path } });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(reload).toHaveBeenCalledOnce();
  },
);

const indexCopy = {
  works: 23,
  writtenAt: Date.UTC(2025, 4, 19, 10, 35),
  editions: 25,
};

test.each([
  ["添加你的第一个资料库文件夹", "恢复"],
  ["浏览…", "不恢复"],
  ["添加", "关闭"],
])("通过「%s」添加有副本的目录，可以选择「%s」", async (name, decision) => {
  const invoke = vi.fn((command: string) => {
    if (command === "plugin:dialog|open") return path;
    if (command === "roots_add") return { ...root, indexCopy };
    if (command === "roots_restore_index") return 7;
    throw new Error(command);
  });
  mockIPC(invoke);
  renderRoots();
  if (name === "添加") {
    fireEvent.change(screen.getByRole("textbox"), { target: { value: path } });
  }
  fireEvent.click(screen.getByRole("button", { name }));

  const dialog = await screen.findByRole("dialog", { name: "恢复资料库索引" });
  expect(dialog.textContent).toContain(
    `这个文件夹里有之前保存的索引（23 件作品，保存于 ${displayDate(indexCopy.writtenAt)}），要恢复吗？`,
  );
  expect(
    invoke.mock.calls.some(([command]) => command === "roots_restore_index"),
  ).toBe(false);
  await act(async () => {
    if (decision === "关闭")
      fireEvent(dialog, new Event("cancel", { cancelable: true }));
    else
      fireEvent.click(within(dialog).getByRole("button", { name: decision }));
  });
  expect(
    invoke.mock.calls.filter(([command]) => command === "roots_restore_index"),
  ).toEqual([
    [
      "roots_restore_index",
      {
        args:
          decision === "恢复" ? { rootId: 1 } : { rootId: 1, restore: false },
      },
    ],
  ]);
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("添加返回空副本时直接登记", async () => {
  const invoke = vi.fn((command: string) => {
    if (command === "roots_add") return { ...root, indexCopy: null };
    throw new Error(command);
  });
  mockIPC(invoke);
  renderRoots();
  fireEvent.change(screen.getByRole("textbox"), { target: { value: path } });
  fireEvent.click(screen.getByRole("button", { name: "添加" }));
  await screen.findByText(/已添加/);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(invoke).toHaveBeenCalledOnce();
});

test("恢复命令报错时显示错误并保留选择", async () => {
  const error = {
    code: "internal",
    message: "无法排队恢复任务",
    detail: null,
    retryable: true,
  } satisfies IpcError;
  mockIPC((command) => {
    if (command === "roots_add") return { ...root, indexCopy };
    if (command === "roots_restore_index") throw error;
    throw new Error(command);
  });
  const report = vi.fn();
  renderRoots(report);
  fireEvent.change(screen.getByRole("textbox"), { target: { value: path } });
  fireEvent.click(screen.getByRole("button", { name: "添加" }));
  const restore = await screen.findByRole("button", { name: "恢复" });
  await act(async () => fireEvent.click(restore));
  expect(report).toHaveBeenCalledWith(error);
  expect(restore).toHaveProperty("disabled", false);
});

test("取消选择不添加文件夹，也保留原先输入的路径", async () => {
  const invoke = vi.fn(() => null);
  mockIPC(invoke);
  const reload = renderRoots();
  const input = screen.getByRole("textbox", { name: "添加资料库文件夹" });
  fireEvent.change(input, { target: { value: path } });
  await act(async () =>
    fireEvent.click(
      screen.getByRole("button", { name: "添加你的第一个资料库文件夹" }),
    ),
  );
  expect(invoke).toHaveBeenCalledOnce();
  expect(invoke).toHaveBeenCalledWith("plugin:dialog|open", {
    options: { directory: true, multiple: false },
  });
  expect(reload).not.toHaveBeenCalled();
  expect(input).toHaveProperty("value", path);
});

test("选中的路径添加失败时留在输入框，可以编辑后手动重试", async () => {
  let fail = true;
  const invoke = vi.fn((command: string) => {
    if (command === "plugin:dialog|open") return path;
    if (command === "app_log") return null;
    if (command === "roots_add" && fail) {
      throw {
        code: "already_exists",
        message: "该根目录已存在",
        detail: null,
        retryable: false,
      } satisfies IpcError;
    }
    if (command === "roots_add") return root;
    throw new Error(command);
  });
  mockIPC(invoke);
  const reload = renderRoots();
  const input = screen.getByRole("textbox", { name: "添加资料库文件夹" });
  await act(async () =>
    fireEvent.click(screen.getByRole("button", { name: "浏览…" })),
  );
  expect(input).toHaveProperty("value", path);
  const error = screen.getByRole("alert");
  expect(error.textContent).toBe("该根目录已存在");
  expect(error.previousElementSibling?.contains(input)).toBe(true);
  expect(reload).not.toHaveBeenCalled();

  fail = false;
  const edited = path + "二";
  fireEvent.change(input, { target: { value: edited } });
  fireEvent.submit(input.closest("form")!);
  await act(async () => {});
  expect(invoke).toHaveBeenCalledWith("roots_add", { args: { path: edited } });
  expect(screen.queryByRole("alert")).toBeNull();
  expect(reload).toHaveBeenCalledOnce();
});
