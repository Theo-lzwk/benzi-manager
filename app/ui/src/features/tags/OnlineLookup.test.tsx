import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { OnlineLookup, rank } from "./OnlineLookup";
import type { GalleryFetchArgs } from "../../ipc";
afterEach(() => {
  cleanup();
  clearMocks();
});
const candidate = {
  title: "合成甲",
  gid: 4000000001,
  token: "abcde00001",
  pages: 12,
  language: "合成语言",
  uploaded: "2031-01-01",
};
const click = async (text: string) =>
  fireEvent.click(await screen.findByText(text));
function setup(
  batch = false,
  failed: boolean | "451" = false,
  rows = [candidate],
) {
  const calls: GalleryFetchArgs[] = [];
  mockIPC((name, payload) => {
    const args = (payload as { args: GalleryFetchArgs })?.args;
    switch (name) {
      case "online_settings_get":
        return { enabled: true };
      case "work_get":
        return {
          card: { id: args.workId, title: "[组] 合成甲【版】", pageCount: 12 },
        };
      case "gallery_fetch":
        calls.push(args);
        return args.workId === 4 || !!args.link;
      case "gallery_search":
        if (failed)
          throw {
            code: failed === "451" ? "region_blocked" : "parse_failed",
            message: "失败",
            retryable: false,
            detail: null,
          };
        return rows;
    }
  });
  render(<OnlineLookup ids={batch ? [1, 2, 3, 4] : [1]} batch={batch} />);
  return calls;
}
test("页数优先，同组按标题相似度", () => {
  const rows = [
    { ...candidate, pages: 15 },
    { ...candidate, pages: 10 },
    { ...candidate, title: "其他" },
    candidate,
  ];
  expect(
    rank(rows, { title: "合成甲", pageCount: 12 }).map((r) => r.item),
  ).toEqual([candidate, rows[2], rows[1], rows[0]]);
});
test("搜索词清理，页数一致且高相似的唯一候选仍须使用", async () => {
  const calls = setup();
  await click("在线查找");
  await click("按标题搜索");
  expect(screen.getByDisplayValue("合成甲")).toBeTruthy();
  await click("搜索");
  await screen.findByText("页数一致");
  expect((screen.getByRole("radio") as HTMLInputElement).checked).toBe(true);
  expect(calls).toEqual([{ workId: 1, link: null }]);
  await click("使用");
  await click("换一个画廊");
  expect(calls[1].link).toBe("https://e-hentai.org/g/4000000001/abcde00001/");
  expect(screen.getByLabelText("画廊链接")).toBeTruthy();
});
test("地区限制给出 451 提示", async () => {
  setup(false, "451");
  await click("在线查找");
  await click("按标题搜索");
  await click("搜索");
  await screen.findByText(
    "E-Hentai 在你所在的地区不可用（HTTP 451）。可以改用粘贴画廊链接。",
  );
});
test("改版提示后可以粘贴链接", async () => {
  const calls = setup(false, true);
  await click("在线查找");
  await click("按标题搜索");
  await click("搜索");
  await screen.findByText("搜索失败，可以改为粘贴画廊链接");
  await click("粘贴链接");
  const link = "https://exhentai.org/g/4000000001/abcde00001/";
  fireEvent.change(screen.getByLabelText("画廊链接"), {
    target: { value: link },
  });
  await click("使用");
  await screen.findByText("完成");
  expect(calls[1].link).toBe(link);
});
test("批量暂停，逐项跳过和全部跳过后仍复用保存的画廊", async () => {
  const calls = setup(true);
  await click("在线查找标签");
  await screen.findByText("跳过");
  expect(calls).toHaveLength(1);
  await click("跳过");
  await screen.findByText("已处理 1 / 4");
  await click("全部跳过需要选择的");
  await screen.findByText("已查找 1 本，跳过 3 本");
  expect(calls.map((x) => x.workId)).toEqual([1, 2, 3, 4]);
});
test("取消后停止队列", async () => {
  const calls = setup(true);
  await click("在线查找标签");
  await screen.findByText("跳过");
  await click("取消");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(calls).toHaveLength(1);
});

test("多个候选必须手选，选择后仍要明确确认", async () => {
  const calls = setup(false, false, [
    candidate,
    { ...candidate, gid: 4000000002, title: "合成乙", pages: 14 },
  ]);
  await click("在线查找");
  await click("按标题搜索");
  await click("搜索");
  const radios = await screen.findAllByRole("radio");
  expect(screen.getByTitle("合成乙").textContent).toContain("合成乙");
  const apply = screen.getByText("使用") as HTMLButtonElement;
  expect(apply.disabled).toBe(true);
  fireEvent.click(radios[1]);
  expect(apply.disabled).toBe(false);
  expect(calls).toHaveLength(1);
  fireEvent.click(apply);
  await screen.findByText("完成");
  expect(calls[1].link).toContain("/4000000002/");
});
