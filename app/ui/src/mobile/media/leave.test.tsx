import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { createApi, type Comic, type Detail } from "../api";
import { Context, defaults } from "../shared";
import { readingStart } from "../navigation";
import { FavoritesView } from "../FavoritesView";
import { FoldComicReader } from "../FoldComicReader";
import { WorkDetailView } from "../WorkDetailView";
import * as transfer from "./leave";
import { LeaveDialog, guardLeave, cancelLeave } from "./leave";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const comic: Comic = {
  editionId: 3,
  workId: 2,
  title: "合成漫画",
  kind: "comic",
  pageCount: 3,
  rev: "inner",
  currentPage: 0,
  adPages: [],
  favoritePages: [],
  progressUpdatedAt: null,
};
const work: Detail = {
  workId: 2,
  title: comic.title,
  kind: "comic",
  rating: null,
  notes: null,
  notesUpdatedAt: null,
  ratingSource: null,
  acquiredAt: null,
  tags: [],
  series: [],
  editions: [
    {
      id: 3,
      name: "合成版本",
      sizeBytes: 5,
      format: "ZIP",
      available: true,
      unavailableReason: null,
      pageCount: 3,
      progress: null,
      mediaProgress: null,
      coverRev: "front",
      adPages: [],
    },
  ],
};

function fixture(
  reader = false,
  role: "reader" | "admin" = "admin",
  denied = false,
  draft?: transfer.Draft,
  detail = work,
  manifest = comic,
) {
  vi.stubGlobal("fetch", vi.fn().mockRejectedValue(new Error("未预期请求")));
  const api = createApi();
  vi.spyOn(api, "canWrite").mockReturnValue(!denied);
  vi.spyOn(api, "getWorkDetail").mockResolvedValue(detail);
  const pages = vi.spyOn(api, "comicPages").mockResolvedValue(manifest);
  const notes = vi
    .spyOn(api, "setWorkNotes")
    .mockImplementation(async (_, notes) => ({ notes, notesUpdatedAt: 1 }));
  const progress = vi
    .spyOn(api, "comicSetProgress")
    .mockImplementation(async (_, body) => ({
      ...body,
      pageCount: 3,
      updatedAt: 2,
      applied: true,
    }));
  const leave = vi.fn();
  const back = () => guardLeave(api, leave);
  if (draft) transfer.restoreDraft(api, draft);
  const view = render(
    <Context.Provider
      value={{
        api,
        identity: { role },
        open: vi.fn(),
        update: vi.fn(),
        clean: true,
        settings: { ...defaults, layoutMode: "single" },
      }}
    >
      {reader ? (
        <FoldComicReader
          editionId={3}
          exit={back}
          initialRating={null}
          takeStart={draft ? undefined : readingStart(Date.now())}
        />
      ) : (
        <WorkDetailView id={2} back={back} tag={vi.fn()} />
      )}
      <LeaveDialog />
      <button data-library-trigger="" onClick={back}>
        切换资料库
      </button>
    </Context.Provider>,
  );
  return { ...view, api, leave, pages, notes, progress };
}
function switchLibrary() {
  fireEvent.click(screen.getByText("切换资料库"));
}
async function write() {
  fireEvent.click(await screen.findByText("添加你的想法"));
  const area = screen.getByLabelText("感想与笔记");
  fireEvent.change(area, { target: { value: "合成草稿" } });
  fireEvent.blur(area, { relatedTarget: screen.getByText("切换资料库") });
  switchLibrary();
  return area;
}
it("笔记取消和保存失败都保留原稿，重试成功才离开", async () => {
  const { api, leave, notes } = fixture();
  const area = await write();
  expect(notes).not.toHaveBeenCalled();
  act(() => {
    expect(cancelLeave(api)).toBe(true);
  });
  expect(leave).not.toHaveBeenCalled();
  expect((area as HTMLTextAreaElement).value).toBe("合成草稿");
  switchLibrary();
  notes.mockRejectedValueOnce(new Error("断连"));
  const dialog = within(screen.getByRole("dialog"));
  fireEvent.click(dialog.getByText("保存"));
  await dialog.findByText(/保存失败/);
  expect(leave).not.toHaveBeenCalled();
  expect((area as HTMLTextAreaElement).value).toBe("合成草稿");
  await act(async () => {
    fireEvent.click(dialog.getByText("保存"));
  });
  expect(notes).toHaveBeenCalledTimes(2);
  expect(notes).toHaveBeenLastCalledWith(2, "合成草稿");
  expect(leave).toHaveBeenCalledOnce();
});
it("放弃未发出的草稿不会写库", async () => {
  const { notes, leave } = fixture();
  await write();
  fireEvent.click(screen.getByText("放弃"));
  expect(notes).not.toHaveBeenCalled();
  expect(leave).toHaveBeenCalledOnce();
});
it("等待已发笔记时撤权，旧回调不能继续切换", async () => {
  const { api, notes, leave } = fixture();
  let finish!: () => void;
  notes.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finish = () => resolve({ notes: "内容", notesUpdatedAt: 1 });
      }),
  );
  fireEvent.click(await screen.findByText("添加你的想法"));
  const area = screen.getByLabelText("感想与笔记");
  fireEvent.change(area, { target: { value: "内容" } });
  fireEvent.blur(area);
  switchLibrary();
  expect(notes).toHaveBeenCalledOnce();
  expect(leave).not.toHaveBeenCalled();
  vi.spyOn(api, "isCurrent").mockReturnValue(false);
  await act(async () => finish());
  expect(leave).not.toHaveBeenCalled();
});
it.each([
  ["reader", false],
  ["admin", true],
] as const)("身份 %s、单库拒写 %s 时详情和阅读均只读", async (role, denied) => {
  const detail = fixture(false, role, denied);
  expect(
    ((await screen.findByText("暂无笔记")) as HTMLButtonElement).disabled,
  ).toBe(true);
  fireEvent.keyDown(screen.getByRole("group", { name: "评分" }), {
    key: "ArrowRight",
  });
  expect(detail.notes).not.toHaveBeenCalled();
  expect(fetch).not.toHaveBeenCalled();
  detail.unmount();
  const { container, pages, progress, leave, unmount } = fixture(
    true,
    role,
    denied,
  );
  await screen.findByAltText("第 1 页");
  expect(pages).toHaveBeenCalledWith(3, true);
  const canvas = container.querySelector(".canvas")!;
  const ev = { pointerId: 1, clientX: window.innerWidth * 0.5, clientY: 40 };
  fireEvent.pointerDown(canvas, ev);
  fireEvent.pointerUp(canvas, ev);
  fireEvent.change(await screen.findByLabelText("页码"), {
    target: { value: "1" },
  });
  await screen.findByAltText("第 2 页");
  const favorite = screen.getByLabelText("收藏") as HTMLButtonElement;
  expect(favorite.disabled).toBe(true);
  fireEvent.click(favorite);
  fireEvent(window, new Event("pagehide"));
  switchLibrary();
  unmount();
  expect(leave).toHaveBeenCalledOnce();
  expect(progress).not.toHaveBeenCalled();
  expect(fetch).not.toHaveBeenCalled();
});
it("离开等在途进度，失败后重试沿用同一页和原时间戳", async () => {
  const { progress, leave, pages } = fixture(true);
  await screen.findByAltText("第 1 页");
  expect(pages).toHaveBeenCalledWith(3, false);
  progress.mockRejectedValueOnce(new Error("离线"));
  fireEvent(window, new Event("pagehide"));
  switchLibrary();
  await screen.findByText(/保存失败/);
  expect(progress).toHaveBeenCalledOnce();
  expect(leave).not.toHaveBeenCalled();
  await act(async () => {
    fireEvent.click(screen.getByText("保存"));
  });
  expect(progress).toHaveBeenCalledTimes(2);
  expect(progress.mock.calls[1]).toEqual(progress.mock.calls[0]);
  expect(leave).toHaveBeenCalledOnce();
});
it("撤权或卸载后不冲刷上一库未提交的进度", async () => {
  const { progress, api, unmount } = fixture(true);
  await screen.findByAltText("第 1 页");
  vi.spyOn(api, "isCurrent").mockReturnValue(false);
  fireEvent(window, new Event("pagehide"));
  unmount();
  expect(progress).not.toHaveBeenCalled();
});

it("系统返回弹窗抢走焦点不会绕过放弃选择而自动写笔记", async () => {
  const { notes, leave } = fixture();
  fireEvent.click(await screen.findByText("添加你的想法"));
  const area = screen.getByLabelText("感想与笔记");
  fireEvent.change(area, { target: { value: "只留在草稿" } });
  switchLibrary();
  fireEvent.blur(area);
  fireEvent.click(screen.getByText("放弃"));
  expect(notes).not.toHaveBeenCalled();
  expect(leave).toHaveBeenCalledOnce();
});

it("首张为广告时只读预览改用内页版本，收藏失败也按同版本修正", async () => {
  const api = createApi();
  vi.spyOn(api, "isMultiLibrary").mockReturnValue(true);
  vi.spyOn(api, "getWorkDetail").mockResolvedValue({
    ...work,
    editions: work.editions.map((v) => ({ ...v, adPages: [0] })),
  });
  const pages = vi
    .spyOn(api, "comicPages")
    .mockResolvedValue({ ...comic, adPages: [0] });
  const value = {
    api,
    identity: { role: "reader" as const },
    open: vi.fn(),
    update: vi.fn(),
    clean: true,
    settings: defaults,
  };
  const view = render(
    <Context.Provider value={value}>
      <WorkDetailView id={2} back={vi.fn()} tag={vi.fn()} />
    </Context.Provider>,
  );
  const thumb = await screen.findByAltText("第 1 页");
  expect(thumb.getAttribute("src")).toContain("thumb/1?v=inner");
  expect(pages).toHaveBeenCalledWith(3, true);
  vi.spyOn(api, "listFavorites").mockResolvedValue({
    groupedByWork: true,
    workCount: 1,
    favoriteCount: 1,
    groups: [
      {
        workId: 2,
        count: 1,
        items: [
          {
            id: 1,
            workId: 2,
            editionId: 3,
            title: work.title,
            available: true,
            coverRev: "front",
            pageIndex: 1,
            pageName: "模拟页",
            createdAt: 1,
          },
        ],
      },
    ],
  });
  view.rerender(
    <Context.Provider value={value}>
      <FavoritesView />
    </Context.Provider>,
  );
  await screen.findByText(work.title);
  const image = view.container.querySelector(".cover img")!;
  expect(image.getAttribute("src")).toContain("thumb/1?v=front");
  await act(async () => {
    fireEvent.error(image);
  });
  expect(image.getAttribute("src")).toContain("thumb/1?v=inner");
  fireEvent.error(image);
  expect(pages.mock.calls).toEqual([
    [3, true],
    [3, true],
  ]);
});

it("触摸选库入口导致笔记失焦且无 relatedTarget 时仍需决定", async () => {
  const { notes, leave } = fixture();
  fireEvent.click(await screen.findByText("添加你的想法"));
  const area = screen.getByLabelText("感想与笔记");
  fireEvent.change(area, { target: { value: "合成触摸草稿" } });
  fireEvent.pointerDown(screen.getByText("切换资料库"), {
    pointerType: "touch",
  });
  fireEvent.blur(area);
  switchLibrary();
  expect(notes).not.toHaveBeenCalled();
  expect(leave).not.toHaveBeenCalled();
  expect(screen.getByRole("dialog", { name: "离开前保存" })).toBeTruthy();
});

function refresh(old: ReturnType<typeof fixture>) {
  vi.spyOn(old.api, "isCurrent").mockReturnValue(false);
  const input = transfer.takeDraft(old.api);
  old.unmount();
  return input;
}
it("原库换代次后保留在途笔记之后的新输入，禁止自动提交", async () => {
  const first = fixture();
  let complete!: () => void;
  first.notes.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        complete = () => resolve({ notes: "早稿", notesUpdatedAt: 2 });
      }),
  );
  fireEvent.click(await screen.findByText("添加你的想法"));
  const area = screen.getByLabelText("感想与笔记");
  fireEvent.change(area, { target: { value: "早稿" } });
  fireEvent.blur(area);
  fireEvent.change(area, { target: { value: "晚稿" } });
  const next = fixture(false, "admin", false, refresh(first));
  await act(async () => complete());
  const restored = await screen.findByLabelText("感想与笔记");
  expect((restored as HTMLTextAreaElement).value).toBe("晚稿");
  fireEvent.blur(restored);
  expect(next.notes).not.toHaveBeenCalled();
  switchLibrary();
  await act(async () => {
    fireEvent.click(within(screen.getByRole("dialog")).getByText("保存"));
  });
  expect(next.notes).toHaveBeenCalledWith(2, "晚稿");
});
it("原库换代次后不重放失败进度，主动保存仍用原时间", async () => {
  const first = fixture(true);
  await screen.findByAltText("第 1 页");
  first.progress.mockRejectedValueOnce(new Error("失败"));
  await act(async () => {
    fireEvent(window, new Event("pagehide"));
  });
  const next = fixture(true, "admin", false, refresh(first));
  await screen.findByAltText("第 1 页");
  await act(async () => {
    fireEvent(window, new Event("pagehide"));
  });
  expect(next.progress).not.toHaveBeenCalled();
  switchLibrary();
  expect(next.progress).not.toHaveBeenCalled();
  await act(async () => {
    fireEvent.click(within(screen.getByRole("dialog")).getByText("保存"));
  });
  expect(next.progress.mock.calls).toEqual(first.progress.mock.calls);
});

it("连续核验中间尚未挂载，已落库笔记不会重放", async () => {
  const original = fixture();
  await write();
  const transient = createApi();
  transfer.restoreDraft(transient, refresh(original)!);
  const next = fixture(false, "admin", false, transfer.takeDraft(transient), {
    ...work,
    notes: "合成草稿",
  });
  await screen.findByText("已保存");
  switchLibrary();
  expect(next.leave).toHaveBeenCalledOnce();
  expect(next.notes).not.toHaveBeenCalled();
});
it("作品版本改变时拒绝交接，原稿不会在后续详情挂载时复活", async () => {
  const original = fixture();
  await write();
  const next = fixture(false, "admin", false, refresh(original), {
    ...work,
    editions: [{ ...work.editions[0], id: 5 }],
  });
  await screen.findByText("添加你的想法");
  expect(screen.queryByText("合成草稿")).toBeNull();
  expect(transfer.takeDraft(next.api)).toBeUndefined();
});
it("进度在途被桌面较新页取代，自动和显式重试都不能重造时间", async () => {
  const original = fixture(true);
  await screen.findByAltText("第 1 页");
  original.progress.mockImplementationOnce(() => new Promise(() => {}));
  fireEvent(window, new Event("pagehide"));
  const before = original.progress.mock.calls[0][1].clientUpdatedAt!;
  const next = fixture(true, "admin", false, refresh(original), work, {
    ...comic,
    currentPage: 2,
    progressUpdatedAt: before + 1,
  });
  await screen.findByAltText("第 3 页");
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 650));
  });
  switchLibrary();
  expect(next.pages).toHaveBeenCalledWith(3, true);
  expect(next.progress).not.toHaveBeenCalled();
  expect(next.leave).toHaveBeenCalledOnce();
});
it("已确认进度换代次后不重新提交，仅新翻页使用新时间", async () => {
  const original = fixture(true);
  await screen.findByAltText("第 1 页");
  await act(async () => {
    fireEvent(window, new Event("pagehide"));
  });
  const before = original.progress.mock.calls[0][1].clientUpdatedAt!;
  const next = fixture(true, "admin", false, refresh(original));
  await screen.findByAltText("第 1 页");
  fireEvent(window, new Event("pagehide"));
  expect(next.progress).not.toHaveBeenCalled();
  vi.spyOn(Date, "now").mockReturnValue(before + 200);
  fireEvent(
    window,
    new CustomEvent("benzi:volumeKey", { detail: { direction: "down" } }),
  );
  await screen.findByAltText("第 2 页");
  await act(async () => {
    fireEvent(window, new Event("pagehide"));
  });
  expect(next.progress).toHaveBeenCalledWith(
    3,
    { page: 1, pageCount: 3, clientUpdatedAt: before + 200 },
    2,
  );
});
