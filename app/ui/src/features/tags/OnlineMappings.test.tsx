import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { useState } from "react";
import { OnlineSettingsGroup } from "../../app/OnlineSettingsGroup";
import { createLibraryMock } from "../../mocks/libraryMock";
import { OnlineMappings } from "./OnlineMappings";

afterEach(() => {
  cleanup();
  clearMocks();
  localStorage.clear();
});

test("在线标签默认关闭，开启后显示来源、许可、下载与更新状态", async () => {
  const invoke = vi.fn(createLibraryMock(1));
  mockIPC(invoke);
  render(<OnlineSettingsGroup />);
  const toggle = screen.getByRole("switch", { name: "允许在线查找 Tag" });
  await waitFor(() => expect(toggle.hasAttribute("disabled")).toBe(false));
  expect(toggle.getAttribute("aria-checked")).toBe("false");
  expect(screen.getByText(/只在你点按钮时联网/)).toBeTruthy();
  expect(screen.queryByText("下载")).toBeNull();
  fireEvent.click(toggle);
  await screen.findByText("未下载");
  expect(
    screen.getByText("Tag 词表来自 EhTagTranslation 项目（CC BY-NC-SA 3.0）"),
  ).toBeTruthy();
  expect(invoke.mock.calls.some(([name]) => name === "ehtag_update")).toBe(
    false,
  );
  fireEvent.click(screen.getByText("下载"));
  await screen.findByText(/版本 6/);
  expect(screen.getByText("更新")).toBeTruthy();
  fireEvent.click(toggle);
  await waitFor(() => expect(screen.queryByText("更新")).toBeNull());
});

test("词表状态读取失败可重试，查状态不触发下载", async () => {
  const mock = createLibraryMock(1);
  let failed = false;
  const invoke = vi.fn(async (name: string) => {
    if (name === "online_settings_get")
      return { enabled: true, newTagName: "zh", contentLimit: 10 };
    if (name === "ehtag_status" && !failed) {
      failed = true;
      throw new Error("模拟读取失败");
    }
    return mock(name);
  });
  mockIPC(invoke);
  render(<OnlineSettingsGroup />);
  fireEvent.click(await screen.findByRole("button", { name: "重试读取词表" }));
  await screen.findByText("未下载");
  const button = screen.getByRole("button", { name: "下载" });
  expect(button).toHaveProperty("disabled", false);
  expect(button.querySelector('[data-icon="arrowDown"]')).toBeTruthy();
  expect(invoke.mock.calls.some(([name]) => name === "ehtag_update")).toBe(
    false,
  );
});

test("词表下载失败可重试", async () => {
  mockIPC((name) =>
    name === "online_settings_get"
      ? { enabled: true, newTagName: "zh", contentLimit: 10 }
      : { version: null, downloadedAt: null, failed: true },
  );
  render(<OnlineSettingsGroup />);
  await screen.findByText("下载失败");
  expect(screen.getByText("下载")).toBeTruthy();
});

test("词表搜索失败时可以重试，不显示空结果", async () => {
  let retry = false;
  mockIPC((name, payload) => {
    if (name === "online_settings_get")
      return { enabled: true, newTagName: "zh", contentLimit: 10 };
    if (
      name === "online_tags_map_list" &&
      payload &&
      "args" in payload &&
      payload.args &&
      typeof payload.args === "object" &&
      "search" in payload.args &&
      payload.args.search === "blue" &&
      !retry
    ) {
      retry = true;
      throw new Error("读取失败");
    }
    return [];
  });
  render(<MappingTest />);
  fireEvent.change(await screen.findByRole("searchbox"), {
    target: { value: "blue" },
  });
  fireEvent.click(screen.getByText("搜索词表"));
  const button = await screen.findByText("搜索失败，重试搜索词表");
  expect(screen.queryByText(/没有可添加的 Tag/)).toBeNull();
  fireEvent.click(button);
  await screen.findByText(/没有可添加的 Tag/);
});

function MappingTest() {
  const [revision, set] = useState(0);
  return (
    <OnlineMappings revision={revision} changed={() => set((v) => v + 1)} />
  );
}
test("联网关闭仍可筛选已屏蔽记录并取消屏蔽", async () => {
  const mock = createLibraryMock(1);
  for (const [raw, action, target] of [
    ["alpha", "map", "合成对应"],
    [" alpha ", "skip", null],
    ["beta", "add", null],
  ])
    await mock("online_tags_map_set", {
      args: {
        namespace: "artist",
        raw,
        action,
        target,
        namespaceOverride: null,
      },
    });
  mockIPC(mock);
  render(<MappingTest />);
  await screen.findByText("artist:beta");
  fireEvent.click(screen.getByLabelText("已屏蔽"));
  expect(screen.queryByText("artist:beta")).toBeNull();
  screen.getByText("artist:alpha");
  expect(screen.queryByText(/作者 · 合成对应/)).toBeNull();
  const restore = screen.getByRole("button", { name: "不导入", pressed: true });
  expect(restore.closest(".online-row.term-blocked")).toBeTruthy();
  expect(restore.classList.contains("term-restore")).toBe(true);
  expect(restore.textContent).toBe("恢复导入");
  expect(restore.querySelector('[data-icon="eye"]')).toBeTruthy();
  fireEvent.click(restore);
  await screen.findByText("没有已屏蔽的 Tag");
  fireEvent.click(screen.getByLabelText("已屏蔽"));
  screen.getByText(/作者 · 合成对应/);
  const buttons = screen.getAllByRole("button", {
    name: "不导入",
    pressed: false,
  });
  expect(buttons).toHaveLength(2);
  for (const button of buttons) {
    expect(button.closest(".term-blocked")).toBeNull();
    expect(button.classList.contains("term-block")).toBe(true);
    expect(button.querySelector('[data-icon="block"]')).toBeTruthy();
  }
});

test("离线包预览跨作品遵守屏蔽偏好，清除后恢复", async () => {
  const mock = createLibraryMock(2);
  await mock("offline_packs_import");
  const preview = (workId: number) =>
    mock("metadata_preview", {
      args: { workId, provider: "offline_eh", externalId: "123" },
    });
  const change = (action: string) =>
    mock("online_tags_map_set", {
      args: {
        namespace: "artist",
        raw: "合成作者",
        action,
        target: null,
        namespaceOverride: null,
      },
    });
  expect(await preview(1)).toMatchObject({ tags: [{ status: "new" }] });
  await change("skip");
  expect(await preview(2)).toMatchObject({
    tags: [{ status: "skipped", reason: "不导入", defaultSelected: false }],
  });
  await change("clear");
  expect(await preview(2)).toMatchObject({
    tags: [{ status: "new", defaultSelected: true }],
  });
});

test("离线包已安装时空对照表也可用", async () => {
  const mock = createLibraryMock(1);
  await mock("offline_packs_import");
  mockIPC(mock);
  render(<MappingTest />);
  await screen.findByText("在线 Tag 对照");
});

test("从词表添加、常用、不导入、改对应与未对照筛选", async () => {
  const mock = createLibraryMock(1);
  await mock("online_settings_set", {
    args: { enabled: true, newTagName: "zh", contentLimit: 10 },
  });
  await mock("ehtag_update");
  mockIPC(mock);
  render(<MappingTest />);
  fireEvent.change(await screen.findByRole("searchbox"), {
    target: { value: "blue" },
  });
  fireEvent.click(screen.getByText("搜索词表"));
  await screen.findByText("添加");
  fireEvent.click(screen.getByLabelText("已屏蔽"));
  expect(screen.queryByText("添加")).toBeNull();
  fireEvent.click(screen.getByText("搜索词表"));
  fireEvent.click(await screen.findByText("添加"));
  const star = await screen.findByRole("button", {
    name: "常用",
    pressed: false,
  });
  expect(star.querySelector('[data-icon="star"]')).toBeTruthy();
  fireEvent.click(star);
  await screen.findByRole("button", { name: "常用", pressed: true });
  fireEvent.click(screen.getByRole("button", { name: "不导入" }));
  await waitFor(() =>
    expect(
      screen
        .getByRole("button", { name: "不导入" })
        .getAttribute("aria-pressed"),
    ).toBe("true"),
  );
  fireEvent.click(screen.getByText("改对应"));
  fireEvent.change(screen.getByLabelText("对应 Tag 名"), {
    target: { value: "合成作者" },
  });
  fireEvent.click(screen.getByText("保存对应"));
  await screen.findByText(/作者 · 合成作者/);
  fireEvent.click(screen.getByRole("checkbox", { name: "未对照" }));
  await screen.findByText("没有未对照的 Tag");
  expect(screen.queryByText(/作者 · 合成作者/)).toBeNull();
});
