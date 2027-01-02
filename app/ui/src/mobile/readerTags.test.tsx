import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { Context, defaults } from "./shared";
import { createApi, type Detail } from "./api";
import { MediaViewerRouter } from "./media/MediaViewerRouter";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const work: Detail = {
  workId: 7,
  kind: "comic",
  title: "合成阅读",
  tags: [],
  rating: null,
  notes: null,
  notesUpdatedAt: null,
  ratingSource: null,
  acquiredAt: null,
  series: [],
  editions: [],
};

async function openReader(layoutMode: "single" | "strip" = "single") {
  vi.stubGlobal("fetch", vi.fn().mockRejectedValue(new Error("未预期请求")));
  vi.stubGlobal(
    "Image",
    class {
      constructor() {
        const img = document.createElement("img");
        img.decode = vi.fn(async () => {});
        return img;
      }
    },
  );
  const api = createApi();
  vi.spyOn(api, "canWrite").mockReturnValue(true);
  vi.spyOn(api, "supportsReadingTags").mockReturnValue(true);
  const read = vi
    .spyOn(api, "getReadingTags")
    .mockRejectedValue(new Error("离线"));
  const progress = vi.spyOn(api, "comicSetProgress");
  const save = vi
    .spyOn(api, "setWorkRating")
    .mockImplementation(async (workId, rating) => ({ workId, rating }));
  const pages = vi.spyOn(api, "comicPages").mockResolvedValue({
    editionId: 3,
    workId: 7,
    kind: "comic",
    title: work.title,
    pageCount: 4,
    currentPage: 1,
    progressUpdatedAt: null,
    rev: "a",
    adPages: [],
    favoritePages: [],
  });
  const { container } = render(
    <Context.Provider
      value={{
        api,
        identity: { role: "admin" },
        settings: { ...defaults, layoutMode },
        update: vi.fn(),
        clean: true,
        open: vi.fn(),
      }}
    >
      <MediaViewerRouter
        work={work}
        target={{ workId: 7, editionId: 3 }}
        exit={vi.fn()}
      />
    </Context.Provider>,
  );
  await screen.findByAltText("第 2 页");
  const canvas = container.querySelector(".canvas")!;
  const roll = canvas.querySelector<HTMLElement>(".pages")!;
  const mid = { pointerId: 1, clientX: innerWidth / 2, clientY: 60 };
  fireEvent.pointerDown(canvas, mid);
  fireEvent.pointerUp(canvas, mid);
  await screen.findByLabelText("页码");
  expect(read).not.toHaveBeenCalled();
  return { roll, canvas, progress, pages, save, read };
}

it("标签读取断网时仍可关闭，阅读缩放和页码不变，抽屉内手势及音量键不翻页", async () => {
  const { canvas, roll, read, pages, progress } = await openReader();
  const left = { pointerId: 1, clientX: 20, clientY: 40 };
  const right = { pointerId: 2, clientX: 100, clientY: 40 };
  fireEvent.pointerDown(canvas, left);
  fireEvent.pointerDown(canvas, right);
  fireEvent.pointerMove(canvas, { ...right, clientX: 180 });
  fireEvent.pointerUp(canvas, left);
  fireEvent.pointerUp(canvas, { ...right, clientX: 180 });
  const before = roll.style.transform;
  expect(before).toContain("scale(2)");
  fireEvent.click(screen.getByLabelText("标签"));
  const drawer = screen.getByRole("dialog", { name: "阅读标签" });
  await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
  fireEvent.pointerDown(drawer, left);
  fireEvent.pointerUp(drawer, { ...left, clientX: 220 });
  fireEvent(
    window,
    new CustomEvent("benzi:volumeKey", { detail: { direction: "down" } }),
  );
  fireEvent.click(screen.getByLabelText("关闭标签面板"));
  expect(roll.style.transform).toBe(before);
  expect(roll.querySelector("img")?.alt).toBe("第 2 页");
  expect(pages).toHaveBeenCalledTimes(1);
  expect(progress).not.toHaveBeenCalled();
});

it("长图面板打断滚动，迟到滚动事件不改页，退出后保留滚动位置", async () => {
  vi.spyOn(HTMLElement.prototype, "scrollIntoView").mockImplementation(
    () => {},
  );
  const { roll, progress } = await openReader("strip");
  roll.scrollTop = 220;
  fireEvent.wheel(roll, { deltaY: 20 });
  fireEvent.click(screen.getByLabelText("标签"));
  fireEvent.scroll(roll);
  fireEvent.keyDown(screen.getByRole("dialog", { name: "阅读标签" }), {
    key: "Escape",
  });
  expect(roll.isConnected).toBe(true);
  expect(roll.scrollTop).toBe(220);
  expect(screen.getByLabelText("页码").getAttribute("value")).toBe("1");
  expect(progress).not.toHaveBeenCalled();
});

it("关闭标签后，按五颗心实际触区预览和保存 1、9、10，不重复提交合成点击", async () => {
  const { save } = await openReader();
  await act(async () => fireEvent.click(screen.getByLabelText("标签")));
  fireEvent.click(screen.getByLabelText("关闭标签面板"));
  fireEvent.click(screen.getByLabelText("作品评分"));
  const row = screen.getByRole("group", { name: "评分" });
  vi.spyOn(row, "getBoundingClientRect").mockReturnValue(
    new DOMRect(66, 120, 200, 44),
  );
  for (const score of [1, 9, 10]) {
    const heart = screen.getByLabelText(Math.ceil(score / 2) + " 颗心");
    const pointer = {
      pointerId: 1,
      pointerType: "touch",
      clientX: 66 + (score - 0.5) * 20,
      button: 0,
    };
    fireEvent.pointerDown(heart, pointer);
    expect(screen.getByLabelText("当前评分").textContent).toBe(score + " / 10");
    await act(async () => fireEvent.pointerUp(heart, pointer));
    fireEvent.click(heart, { detail: 1, clientX: pointer.clientX });
    expect(screen.getByLabelText("当前评分").textContent).toBe(score + " / 10");
  }
  expect(save.mock.calls).toEqual([
    [7, 1],
    [7, 9],
    [7, 10],
  ]);
});
