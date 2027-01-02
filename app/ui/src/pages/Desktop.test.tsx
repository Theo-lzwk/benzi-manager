import { samplePrefix } from "../mocks/desktop";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
  waitFor,
} from "@testing-library/react";
import { afterEach, test, expect } from "vitest";
import { App } from "../App";
import { createLibraryMock } from "../mocks/libraryMock";
import { defaultLibraryQuery } from "../state/uiPrefs";
import {
  bindScrollMemory,
  captureScrollMemory,
  type PageMemory,
} from "../state/pageMemory";

let lifetime = new AbortController();
afterEach(() => {
  lifetime.abort();
  lifetime = new AbortController();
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
        return [
          { name: "示例分卷", seriesId: 1, workCount: 4, previewCovers },
          ...[1, 2, 3].map((count) => ({
            name: "拼接样例" + count,
            seriesId: count + 1,
            workCount: count,
            previewCovers: previewCovers.slice(0, count),
          })),
        ];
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
  expect(screen.queryByRole("heading", { name: "推荐队列" })).toBeNull();
  const shortcuts = within(
    await screen.findByRole("navigation", { name: "本库快捷入口" }),
  );
  for (const name of ["最近添加", "高评分", "探索"])
    expect(shortcuts.getByRole("button", { name })).toHaveProperty(
      "disabled",
      false,
    );
  expect(screen.getByRole("region", { name: "后台状态" }).parentElement).toBe(
    screen.getByRole("button", { name: "设置" }).parentElement,
  );
  const click = async (name: string) =>
    fireEvent.click(await screen.findByRole("button", { name }));
  await click("资料库");
  await click("更多");
  expect(screen.queryByRole("menuitem", { name: "合集总览" })).toBeNull();
  fireEvent.click(screen.getByRole("menuitem", { name: "重置搜索和筛选" }));
  localStorage.setItem(samplePrefix + "coverFit", "contain");
  await click("合集");
  const collection = await screen.findByRole("button", {
    name: /示例选集.*4 部作品/,
  });
  const wall = collection.closest<HTMLElement>(".collage-wall")!;
  expect(zoom(wall, 100)).toBe(false);
  expect(wall.dataset.scale).toBe("small");
  await click("更多");
  expect(document.activeElement).toBe(screen.getByTitle("小卡片"));
  fireEvent.click(screen.getByTitle("中卡片"));
  expect(wall.dataset.scale).toBe("medium");
  await click("更多");
  expect(collection.querySelector(".collage.cover-fit-contain")).toBeNull();
  expect(collection.querySelectorAll("img")).toHaveLength(4);
  fireEvent.click(collection);
  await screen.findByRole("combobox", { name: "搜索作品" });
  await click("系列");
  const series = await screen.findByRole("button", { name: /示例分卷/ });
  expect(zoom(series, -100)).toBe(false);
  expect(screen.queryByTitle("大卡片")).toBeNull();
  await click("更多");
  expect(
    within(screen.getByRole("dialog", { name: "更多" })).getByTitle("大卡片"),
  ).toBeTruthy();
  expect(screen.getByTitle("大卡片").getAttribute("aria-pressed")).toBe("true");
  expect(document.activeElement).toBe(screen.getByTitle("大卡片"));
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(document.activeElement).toBe(
    screen.getByRole("button", { name: "更多" }),
  );
  await click("文字列表");
  expect(zoom(series, 100)).toBe(false);
  await click("更多");
  expect(screen.queryByTitle("大卡片")).toBeNull();
  await click("更多");
  await click("封面墙");
  expect(series.closest<HTMLElement>(".collage-wall")?.dataset.scale).toBe(
    "large",
  );
  for (const count of [1, 2, 3, 4]) {
    const collage = series
      .closest(".collage-wall")
      ?.querySelector(`.collage[data-count="${count}"]`);
    expect(collage?.querySelectorAll("img")).toHaveLength(count);
    expect(collage?.classList.contains("cover-fit-contain")).toBe(false);
  }
  await click("多选");
  fireEvent.click(series);
  expect(within(series).getByTitle("示例分卷")).toBeTruthy();
  expect(series.getAttribute("aria-pressed")).toBe("true");
  await click("多选");
  fireEvent.click(series);
  await screen.findByLabelText("搜索系列作品");
  await click("文字列表");
  const grid = await screen.findByRole("grid", { name: "作品列表" });
  const cells = await within(grid).findAllByRole("gridcell");
  expect(zoom(cells[0], 100)).toBe(false);
  expect(localStorage.getItem(samplePrefix + "gridDensity")).toBeNull();
});

function side(button = 3) {
  for (const type of ["mousedown", "mouseup", "auxclick"]) {
    const e = new MouseEvent(type, { button, bubbles: true, cancelable: true });
    fireEvent(window, e);
    expect(e.defaultPrevented).toBe(true);
  }
}
function setup() {
  const mock = createLibraryMock(50, lifetime.signal);
  mockIPC(
    (name, args) => {
      if (name === "series_members") return [1, 6, 11];
      return mock(name, args);
    },
    { shouldMockEvents: true },
  );
  render(<App />);
}
async function click(name: string) {
  fireEvent.click(await screen.findByRole("button", { name }));
}
test("主页经系列、系列详情、作品进入阅读器，逐层返回并在分叉后清空前进", async () => {
  setup();
  await click("系列");
  const search = await screen.findByLabelText("搜索系列");
  fireEvent.change(search, { target: { value: "示例" } });
  fireEvent.click(await screen.findByText("示例系列"));
  const sort = await screen.findByRole("button", {
    name: "作品排序：系列顺序",
  });
  fireEvent.click(sort);
  fireEvent.click(screen.getByRole("menuitemradio", { name: "标题" }));
  const grid = await screen.findByRole("listbox");
  expect(zoom(grid, 100)).toBe(false);
  fireEvent.contextMenu((await within(grid).findAllByRole("option"))[0]);
  fireEvent.click(await screen.findByRole("menuitem", { name: "作品详情" }));
  await click("打开");
  await screen.findByRole("dialog", { name: "查看器" });
  side();
  await waitFor(() =>
    expect(screen.queryByRole("dialog", { name: "查看器" })).toBeNull(),
  );
  await screen.findByRole("heading", { name: "作品详情" });
  side();
  expect(
    await screen.findByRole("button", { name: "作品排序：标题" }),
  ).toBeTruthy();
  side();
  expect(
    (await screen.findByLabelText<HTMLInputElement>("搜索系列")).value,
  ).toBe("示例");
  side();
  await screen.findByRole("region", { name: "主页" });
  side(4);
  await screen.findByLabelText("搜索系列");
  await click("收藏");
  side(4);
  await screen.findByRole("region", { name: "收藏" });
});
function zoom(node: HTMLElement, deltaY: number) {
  // happy-dom 的 WheelEvent 只继承 UIEvent，构造时会忽略 ctrlKey。
  const event = new WheelEvent("wheel", {
    bubbles: true,
    cancelable: true,
    deltaY,
  });
  Object.defineProperty(event, "ctrlKey", { value: true });
  return fireEvent(node, event);
}
test("Ctrl 滚轮在档位边界也拦截，普通滚轮不拦截，排序可回退和分叉", async () => {
  setup();
  await click("资料库");
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  expect(fireEvent.wheel(grid, { deltaY: 100 })).toBe(true);
  for (const deltaY of [100, 100, 100, -100, -100, -100]) {
    expect(zoom(grid, deltaY)).toBe(false);
    if (deltaY === 100)
      expect(["6", "8"]).toContain(
        localStorage.getItem(samplePrefix + "gridDensity"),
      );
  }
  expect(localStorage.getItem(samplePrefix + "gridDensity")).toBe("5");
  await click("文字列表");
  const rows = await screen.findByRole("rowgroup");
  expect(zoom(rows, 100)).toBe(false);
  expect(localStorage.getItem(samplePrefix + "gridDensity")).toBe("5");
  await click("封面墙");
  await click("排序：加入时间");
  fireEvent.click(screen.getByRole("menuitemradio", { name: "标题" }));
  side();
  await click("排序：加入时间");
  fireEvent.click(screen.getByRole("menuitemradio", { name: "评分" }));
  side(4);
  await screen.findByRole("button", { name: "排序：评分" });
  await click("收藏");
  const favorites = await screen.findByRole("region", { name: "收藏" });
  expect(zoom(favorites, -100)).toBe(false);
  expect(favorites.dataset.scale).toBe("large");
  expect(zoom(favorites, -100)).toBe(false);
  expect(favorites.dataset.scale).toBe("large");
  await click("更多");
  expect(document.activeElement).toBe(screen.getByTitle("大卡片"));
  fireEvent.click(screen.getByTitle("小卡片"));
  expect(favorites.dataset.scale).toBe("small");
});

test("缩放后首个可见作品所在行保留偏移，跨页返回仍落在该行", async () => {
  setup();
  await click("资料库");
  const grid = await screen.findByRole("listbox", { name: "封面墙" });
  Object.defineProperties(grid, {
    clientWidth: { value: 1024 },
    clientHeight: { value: 400 },
  });
  grid.scrollTop = 4 * 330 + 11;
  fireEvent.scroll(grid);
  await waitFor(() => expect(grid.querySelector("#work-1")).toBeNull());
  // 滚轮事件可先于滚动测量的下一帧到达。
  grid.scrollTop += 3;
  expect(zoom(grid, 100)).toBe(false);
  // 原首项 21 从第 5 行进入 6 列布局的第 4 行。
  const expected = 3 * (330 + (((1024 - 5 * 16) / 6 - 180) * 256) / 180) + 14;
  expect(grid.scrollTop).toBeCloseTo(expected);
  await click("收藏");
  side();
  const restored = await screen.findByRole("listbox", { name: "封面墙" });
  await waitFor(() => expect(restored.scrollTop).toBeCloseTo(expected));
});

test("非虚拟列表返回时按条目 ID 和偏移恢复，排序变动不丢失锚点", () => {
  const memory: PageMemory = { values: {} };
  const area = document.createElement("div");
  const first = document.createElement("div");
  const second = document.createElement("div");
  first.dataset.scrollAnchor = "1";
  second.dataset.scrollAnchor = "2";
  area.append(first, second);
  document.body.append(area);
  try {
    area.scrollTop = 110;
    area.getBoundingClientRect = () => new DOMRect(0, 0, 200, 100);
    first.getBoundingClientRect = () =>
      new DOMRect(0, -area.scrollTop, 200, 100);
    second.getBoundingClientRect = () =>
      new DOMRect(0, 100 - area.scrollTop, 200, 100);
    captureScrollMemory(memory, area);
    expect(memory.scrollAnchor).toEqual({ id: "2", offset: -10 });
    // 旧锚点前面又插入一行，返回时应按同一 ID 恢复而非旧像素。
    area.scrollTop = 0;
    second.getBoundingClientRect = () =>
      new DOMRect(0, 200 - area.scrollTop, 200, 100);
    const unbind = bindScrollMemory(memory, area);
    expect(area.scrollTop).toBe(210);
    unbind();
  } finally {
    area.remove();
  }
});

test("系列页与系列成员页均使用统一 SortMenu 下拉，支持键盘导航与复原焦点", async () => {
  setup();
  await click("系列");
  await screen.findByText("示例系列");
  expect(document.querySelector(".series-page select")).toBeNull();

  // 系列排序下拉：默认作品数量，键盘切换至名称并还原焦点
  const seriesSort = screen.getByRole("button", { name: "系列排序：作品数量" });
  expect(seriesSort.getAttribute("aria-haspopup")).toBe("menu");
  fireEvent.keyDown(seriesSort, { key: "ArrowDown" });
  const menu = within(screen.getByRole("menu", { name: "系列排序" }));
  const countOpt = menu.getByRole("menuitemradio", { name: "作品数量" });
  expect(countOpt.getAttribute("aria-checked")).toBe("true");
  expect(document.activeElement).toBe(countOpt);
  fireEvent.keyDown(countOpt, { key: "ArrowDown" });
  const nameOpt = menu.getByRole("menuitemradio", { name: "名称" });
  expect(document.activeElement).toBe(nameOpt);
  fireEvent.keyDown(nameOpt, { key: "Enter" });
  expect(screen.queryByRole("menu", { name: "系列排序" })).toBeNull();
  const updatedSeriesSort = screen.getByRole("button", {
    name: "系列排序：名称",
  });
  expect(document.activeElement).toBe(updatedSeriesSort);

  // 进入系列详情，验证作品排序下拉及 Esc 返回焦点
  fireEvent.click(await screen.findByText("示例系列"));
  const memberSort = await screen.findByRole("button", {
    name: "作品排序：系列顺序",
  });
  expect(document.querySelector(".series-page select")).toBeNull();
  fireEvent.click(memberSort);
  const memberMenu = within(screen.getByRole("menu", { name: "作品排序" }));
  expect(
    memberMenu
      .getByRole("menuitemradio", { name: "系列顺序" })
      .getAttribute("aria-checked"),
  ).toBe("true");
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(screen.queryByRole("menu", { name: "作品排序" })).toBeNull();
  expect(document.activeElement).toBe(memberSort);
});

test("Tag 管理恢复中，侧键和解绑不覆盖原滚动值，用户主动滚动仍可接管", () => {
  const memory: PageMemory = { values: {}, top: 507 };
  const area = document.createElement("div");
  area.className = "tag-settings-page";
  let top = 0,
    max = 0;
  Object.defineProperty(area, "scrollTop", {
    get: () => top,
    set: (value: number) => {
      top = Math.min(max, value);
    },
  });
  document.body.append(area);
  try {
    for (const button of [4, 3]) {
      const unbind = bindScrollMemory(memory, area);
      fireEvent.pointerDown(area, { button });
      captureScrollMemory(memory, area);
      expect(memory.top).toBe(507);
      unbind();
      expect(memory.top).toBe(507);
    }
    max = 900;
    bindScrollMemory(memory, area)();
    expect(top).toBe(507);
    max = 210;
    const unbind = bindScrollMemory(memory, area);
    fireEvent.wheel(area, { deltaY: -90 });
    area.scrollTop = 120;
    fireEvent.scroll(area);
    expect(memory.top).toBe(120);
    unbind();
    expect(memory.top).toBe(120);
  } finally {
    area.remove();
  }
});
