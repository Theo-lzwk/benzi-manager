import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { IpcError } from "../../ipc";
import { FeedbackContext } from "../../state/feedback";
import { RootsPage } from "./RootsPage";

const path = "Z:\\" + "合成路径\\".repeat(60) + "合成根目录";
const root = { id: 1, displayName: "合成根目录" };

function renderRoots(report = vi.fn(), withRoot = false) {
  const reload = vi.fn();
  render(
    <FeedbackContext.Provider
      value={{ report, notify: () => {}, mountToasts: () => () => {} }}
    >
      <RootsPage
        roots={
          withRoot
            ? [
                {
                  ...root,
                  indexCopyProtected: true,
                  volumeId: 1,
                  path,
                  lastKnownPath: path,
                  online: true,
                  enabled: true,
                  editionCount: 0,
                  missingCount: 2,
                  lastFullScanAt: null,
                  lastCheckAt: null,
                  scanning: false,
                },
              ]
            : []
        }
        scanning={new Set()}
        reload={reload}
        removed={() => {}}
      />
    </FeedbackContext.Provider>,
  );
  return reload;
}

test("未完成恢复时提示已保护原副本", () => {
  renderRoots(vi.fn(), true);
  expect(screen.getByText(/已暂停覆盖/)).toBeTruthy();
});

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

test("确认清理仅传入当前根目录并刷新", async () => {
  const invoke = vi.fn(() => ({ editionsRemoved: 2, worksRemoved: 1 }));
  mockIPC(invoke);
  const reload = renderRoots(vi.fn(), true);
  fireEvent.click(screen.getByText("清理失效（2）"));
  expect(invoke).not.toHaveBeenCalled();
  await act(async () => fireEvent.click(screen.getByText("确认清理")));
  expect(invoke).toHaveBeenCalledWith("roots_prune_missing", {
    args: { rootId: root.id },
  });
  expect(reload).toHaveBeenCalledOnce();
});
test("根目录垃圾桶打开删除记录确认框", async () => {
  const invoke = vi.fn();
  mockIPC(invoke);
  renderRoots(vi.fn(), true);
  const button = screen.getByRole("button", { name: "删除" });
  expect(button.title).toBe("删除记录");
  expect(button.querySelector("svg")?.dataset.icon).toBe("trash");
  fireEvent.click(button);
  expect(invoke).not.toHaveBeenCalled();
  await act(async () =>
    fireEvent.click(screen.getByRole("button", { name: "删除记录" })),
  );
  expect(invoke).toHaveBeenCalledWith("roots_remove", { args: { rootId: 1 } });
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
