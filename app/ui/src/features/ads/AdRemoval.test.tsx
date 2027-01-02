import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { commands } from "../../ipc";
import { samplePrefix } from "../../mocks/desktop";
import { HiddenAds } from "./Ads";
import { FeedbackContext } from "../../state/feedback";

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.restoreAllMocks();
});
function setup(folder: boolean, pages = [1, 4]) {
  const plan = {
    editionId: 3,
    path: folder ? "样本/目录" : "样本/合成.cbz",
    folder,
    pages,
    revision: "demo",
  };
  vi.spyOn(commands, "adsReasons").mockResolvedValue(
    pages.map((page) => ({ page, reason: "manual" })),
  );
  vi.spyOn(commands, "adsRemovalPreview").mockResolvedValue(plan);
  const remove = vi.spyOn(commands, "adsRemovePages").mockResolvedValue(2);
  const notify = vi.fn();
  const onLoad = vi.fn();
  render(
    <FeedbackContext.Provider
      value={{ report: vi.fn(), notify, mountToasts: () => () => {} }}
    >
      <HiddenAds allowRemoval editionId={3} rev="1" onLoad={onLoad} />
    </FeedbackContext.Provider>,
  );
  return { plan, notify, remove, onLoad };
}
test.each([true, false])(
  "确认路径、页码和回收方式，防止重复提交 %s",
  async (folder) => {
    const { plan, notify, remove } = setup(folder);
    let finish: (n: number) => void = () => {};
    remove.mockReturnValue(
      new Promise((resolve) => {
        finish = resolve;
      }),
    );
    fireEvent.click(await screen.findByText("删除广告页"));
    expect(await screen.findByText(plan.path)).toBeTruthy();
    expect(screen.getByText(/共 2 张广告页 · 第 2、5 页/)).toBeTruthy();
    expect(
      screen.getByText(folder ? /这些图片将移到/ : /原压缩包将移到/),
    ).toBeTruthy();
    fireEvent.click(screen.getByLabelText("以后不再询问"));
    const submit = screen.getByText("确认删除");
    fireEvent.click(submit);
    fireEvent.click(submit);
    expect(remove).toHaveBeenCalledTimes(1);
    expect(remove).toHaveBeenCalledWith(plan);
    finish(2);
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith("已删除 2 张广告页，原文件在回收站"),
    );
    expect(localStorage.getItem(samplePrefix + "ads.confirmDelete")).toBe(
      "false",
    );
    expect(
      localStorage.getItem(samplePrefix + "duplicates.confirmDelete"),
    ).toBeNull();
  },
);
test("无标记不显示按钮", async () => {
  const { remove, onLoad } = setup(false, []);
  await waitFor(() => expect(onLoad).toHaveBeenCalledWith(3, []));
  expect(screen.queryByText("删除广告页")).toBeNull();
  expect(remove).not.toHaveBeenCalled();
});
test("关闭询问仍核对操作快照", async () => {
  localStorage.setItem(samplePrefix + "ads.confirmDelete", "false");
  const { remove, plan } = setup(true);
  fireEvent.click(await screen.findByText("删除广告页"));
  await waitFor(() => expect(remove).toHaveBeenCalledWith(plan));
  expect(screen.queryByText("确认删除")).toBeNull();
});
