import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "../../App";
import { EVENTS } from "../../ipc";
import { emitMockEvent } from "../../ipc/mockEvents";
import { createLibraryMock, previewCover } from "../../mocks/libraryMock";
let lifetime: AbortController;
async function mount(count = 6) {
  lifetime = new AbortController();
  const invoke = vi.fn(createLibraryMock(count, lifetime.signal));
  mockIPC(invoke, { shouldMockEvents: true });
  render(<App preview={previewCover} />);
  fireEvent.click(
    await screen.findByRole("button", {
      name: count ? /重复作品\s*3/ : "重复作品",
    }),
  );
  await screen.findByRole("tab", {
    name: count ? "完全相同（1）" : "完全相同（0）",
  });
  return invoke;
}
afterEach(() => {
  lifetime.abort();
  cleanup();
  clearMocks();
  localStorage.clear();
});
test("分类、建议、忽略和撤销更新待处理数", async () => {
  const invoke = await mount();
  expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual([
    "完全相同（1）",
    "同一作品的多个版本（1）",
    "疑似重复（1）",
  ]);
  fireEvent.click(screen.getByRole("tab", { name: "疑似重复（1）" }));
  expect(screen.getAllByText("建议保留")).toHaveLength(1);
  fireEvent.click(screen.getByText("不是重复"));
  await screen.findByText("已忽略（1）");
  expect(invoke).toHaveBeenCalledWith("duplicates_ignore", {
    args: { kind: "suspected", key: "suspected", members: [5, 6] },
  });
  expect(screen.getByRole("button", { name: /重复作品\s*2/ })).toBeTruthy();
  fireEvent.click(screen.getByText("已忽略（1）"));
  fireEvent.click(screen.getByText("撤销忽略"));
  await screen.findByText("疑似重复（1）");
  expect(invoke).toHaveBeenCalledWith("duplicates_unignore", {
    args: { kind: "suspected", key: "suspected", members: [5, 6] },
  });
});
test("打开位置与详情对应所选版本", async () => {
  const invoke = await mount();
  fireEvent.click(screen.getAllByText("在资源管理器中显示")[1]);
  fireEvent.click(screen.getAllByText("详情")[1]);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("work_get", { args: { workId: 2 } }),
  );
  expect(invoke).toHaveBeenCalledWith("edition_reveal", {
    args: { editionId: 2 },
  });
});
test("封面首次加载失败后在该版本就绪时重试", async () => {
  await mount();
  const member = screen.getAllByText("阅读")[0].closest(".duplicate-member")!;
  fireEvent.error(member.querySelector("img")!);
  expect(member.querySelector("img")).toBeNull();
  await act(() =>
    emitMockEvent(EVENTS.thumbReady, { items: [{ editionId: 1, rev: "2a" }] }),
  );
  expect(member.querySelector("img")).not.toBeNull();
});

test("阅读所选版本", async () => {
  const invoke = await mount();
  fireEvent.click(screen.getAllByText("阅读")[1]);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("pages_info", {
      args: { editionId: 2, page: 0 },
    }),
  );
});
test("没有重复组时不显示侧栏数字", async () => {
  await mount(0);
  await screen.findByText("暂无重复作品");
  expect(
    screen
      .getByRole("button", { name: "重复作品" })
      .querySelector(".sidebar-count"),
  ).toBeNull();
});
