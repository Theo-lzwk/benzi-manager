import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, test, expect } from "vitest";
import { App } from "../App";
import { createLibraryMock } from "../mocks/libraryMock";
import { defaultLibraryQuery } from "../state/uiPrefs";

const lifetime = new AbortController();
afterEach(() => {
  lifetime.abort();
  cleanup();
  clearMocks();
  localStorage.clear();
});
test("首页、资料库更多菜单、合集及系列拼贴与列表切换", async () => {
  const mock = createLibraryMock(6, lifetime.signal);
  const previewCovers = [1, 2, 3, 4].map((editionId) => ({
    editionId,
    coverRev: "abc",
  }));
  mockIPC(
    (name, args) => {
      if (name === "series_list")
        return [{ name: "示例分卷", seriesId: 1, workCount: 4, previewCovers }];
      if (name === "series_members") return [1, 2, 3, 4];
      if (name === "collections_list")
        return [
          {
            name: "示例选集",
            id: 1,
            query: defaultLibraryQuery,
            count: 4,
            tags: [],
            missingTags: [],
            seriesName: null,
            previewCovers,
          },
        ];
      return mock(name, args);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
  expect(screen.getByRole("heading", { name: "推荐队列" })).toBeTruthy();
  expect(
    screen.getByRole("region", { name: "后台状态" }).parentElement,
  ).toBe(screen.getByRole("button", { name: "设置" }).parentElement);
  const click = async (name: string) =>
    fireEvent.click(await screen.findByRole("button", { name }));
  await click("资料库");
  await click("更多");
  fireEvent.click(screen.getByRole("menuitem", { name: "合集总览" }));
  const collection = await screen.findByRole("button", {
    name: /示例选集.*4 部作品/,
  });
  expect(collection.querySelectorAll("img")).toHaveLength(4);
  fireEvent.click(collection);
  await screen.findByRole("combobox", { name: "搜索作品" });
  await click("系列");
  const series = await screen.findByRole("button", { name: /示例分卷/ });
  expect(series.querySelectorAll("img")).toHaveLength(4);
  await click("多选");
  fireEvent.click(series);
  expect(within(series).getByTitle("示例分卷")).toBeTruthy();
  expect(series.getAttribute("aria-pressed")).toBe("true");
  await click("多选");
  fireEvent.click(series);
  await screen.findByLabelText("搜索系列作品");
  await click("文字列表");
  const grid = await screen.findByRole("grid", { name: "作品列表" });
  await within(grid).findAllByRole("gridcell");
});
