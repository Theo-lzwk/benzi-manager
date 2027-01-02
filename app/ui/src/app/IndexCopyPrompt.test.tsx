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
import type { IpcError, RootDto, RestoreIndexArgs } from "../ipc";
import { createLibraryMock } from "../mocks/libraryMock";
import { AppFrame } from "./AppFrame";

const path = "Z:\\" + "合成路径\\".repeat(60) + "合成根目录";
const indexCopy = {
  works: 23,
  writtenAt: new Date(2025, 4, 19, 10, 35).getTime(),
  editions: 25,
};
const root = {
  id: 1,
  volumeId: 1,
  displayName: "合成根目录",
  path,
  lastKnownPath: path,
  online: true,
  offlineReason: null,
  enabled: true,
  editionCount: 0,
  missingCount: 0,
  lastFullScanAt: null,
  lastCheckAt: null,
  scanning: false,
  pendingIndexCopy: indexCopy,
} satisfies RootDto;
const promptName = "恢复资料库索引";

let lifetime: AbortController;
afterEach(() => {
  lifetime.abort();
  cleanup();
  localStorage.removeItem("benzi.ui.sidebar.groups");
  clearMocks();
});

function setup({
  existing = [],
  copy = indexCopy,
  addDelay,
  decisionError,
}: {
  existing?: RootDto[];
  copy?: RootDto["pendingIndexCopy"];
  addDelay?: Promise<void>;
  decisionError?: IpcError;
} = {}) {
  lifetime = new AbortController();
  const mock = createLibraryMock(0, lifetime.signal);
  let roots = existing;
  const invoke = vi.fn(
    (command: string, payload?: Parameters<typeof mock>[1]) => {
      switch (command) {
        case "plugin:dialog|open":
          return path;
        case "roots_list":
          return roots;
        case "roots_add":
          return (async () => {
            await addDelay;
            roots = [...roots, { ...root, pendingIndexCopy: copy }];
            return { ...root, indexCopy: copy, pendingIndexCopy: null };
          })();
        case "roots_restore_index": {
          if (decisionError) throw decisionError;
          const { rootId } = (payload as { args: RestoreIndexArgs }).args;
          roots = roots.map((listed) =>
            listed.id === rootId
              ? { ...listed, pendingIndexCopy: null }
              : listed,
          );
          return 7;
        }
        default:
          return mock(command, payload);
      }
    },
  );
  mockIPC(invoke, { shouldMockEvents: true });
  render(<AppFrame />);
  return invoke;
}

async function addFrom(name: string) {
  fireEvent.click(screen.getByRole("button", { name: "文件夹" }));
  fireEvent.click(screen.getByRole("button", { name: "根目录" }));
  if (name === "添加") {
    const input = screen.getByRole("textbox", { name: "添加资料库文件夹" });
    fireEvent.change(input, { target: { value: path } });
  }
  fireEvent.click(await screen.findByRole("button", { name }));
}

test.each([
  ["添加你的第一个资料库文件夹", "恢复"],
  ["浏览…", "不恢复"],
  ["添加", "关闭"],
])("通过「%s」添加有副本的目录，可以选择「%s」", async (name, decision) => {
  const invoke = setup();
  await addFrom(name);

  const dialog = await screen.findByRole("dialog", { name: promptName });
  expect(invoke).toHaveBeenCalledWith("roots_add", { args: { path } });
  expect(dialog.textContent).toContain(path);
  expect(dialog.textContent).toContain(
    "这个文件夹里有之前保存的索引（23 件作品，保存于 2025/05/19 10:35），要恢复吗？",
  );
  expect(
    invoke.mock.calls.filter(([command]) => command === "roots_restore_index"),
  ).toEqual([]);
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
  expect(screen.queryByRole("dialog", { name: promptName })).toBeNull();
});

test("添加响应前切页，恢复提示仍出现且回答后不再弹出", async () => {
  let finishAdd!: () => void;
  const addDelay = new Promise<void>((resolve) => {
    finishAdd = resolve;
  });
  const invoke = setup({ addDelay });
  await addFrom("添加");
  expect(invoke).toHaveBeenCalledWith("roots_add", { args: { path } });
  fireEvent.click(screen.getByRole("button", { name: "资料库" }));
  expect(screen.queryByRole("heading", { name: "根目录" })).toBeNull();
  expect(screen.queryByRole("dialog", { name: promptName })).toBeNull();

  await act(async () => finishAdd());
  const dialog = await screen.findByRole("dialog", { name: promptName });
  const reads = () =>
    invoke.mock.calls.filter(([command]) => command === "roots_list").length;
  const beforeAnswer = reads();
  fireEvent.click(within(dialog).getByRole("button", { name: "恢复" }));
  await waitFor(() => expect(reads()).toBeGreaterThan(beforeAnswer));
  expect(invoke).toHaveBeenCalledWith("roots_restore_index", {
    args: { rootId: 1 },
  });
  fireEvent.click(screen.getByRole("button", { name: "根目录" }));
  await screen.findByRole("heading", { name: "根目录" });
  expect(screen.queryByRole("dialog", { name: promptName })).toBeNull();
});

test("根目录列表中的待决副本按完整路径逐个提示", async () => {
  const secondPath = "Z:\\另一处\\合成根目录";
  const second = {
    ...root,
    id: 2,
    path: null,
    lastKnownPath: secondPath,
    online: false,
  };
  const prefix = "\\\\?\\";
  const invoke = setup({
    existing: [{ ...root, path: prefix + path }, second],
  });
  const first = await screen.findByRole("dialog", { name: promptName });
  expect(first.textContent).toContain(path);
  expect(first.textContent).not.toContain(prefix);
  fireEvent.click(within(first).getByRole("button", { name: "不恢复" }));
  const last = await waitFor(() => {
    const dialog = screen.getByRole("dialog", { name: promptName });
    expect(dialog.textContent).toContain(secondPath);
    return dialog;
  });
  fireEvent.click(within(last).getByRole("button", { name: "恢复" }));
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: promptName })).toBeNull(),
  );
  expect(invoke).toHaveBeenCalledWith("roots_restore_index", {
    args: { rootId: 2 },
  });
});

test("添加返回空副本时直接登记", async () => {
  setup({ copy: null });
  await addFrom("添加");
  await screen.findByText(/已添加/);
  await screen.findByText("合成根目录");
  expect(screen.queryByRole("dialog", { name: promptName })).toBeNull();
});

test("恢复命令报错时显示错误并保留选择", async () => {
  const error = {
    code: "internal",
    message: "无法排队恢复任务",
    detail: null,
    retryable: true,
  } satisfies IpcError;
  setup({ existing: [root], decisionError: error });
  const restore = await screen.findByRole("button", { name: "恢复" });
  await act(async () => fireEvent.click(restore));
  expect(screen.getByText(error.message)).toBeTruthy();
  expect(restore).toHaveProperty("disabled", false);
});
