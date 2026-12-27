import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { clearLookupCacheForTests, OnlineLookup, rank } from "./OnlineLookup";
import type { GalleryFetchArgs } from "../../ipc";
afterEach(() => {
  clearLookupCacheForTests();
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
          card: {
            id: args.workId,
            title: "(C101) [社团] 合成甲【版】 (原作)（附注）",
            pageCount: 12,
          },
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
test("批量暂停，逐项跳过和全部跳过后仍复用保存的画廊", async () => {
  const calls = setup(true);
  expect(
    (await screen.findByText("在线查找")).querySelector(
      '[data-icon="onlineLookup"]',
    ),
  ).toBeTruthy();
  await click("在线查找");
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
  await click("在线查找");
  await screen.findByText("跳过");
  await click("取消");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(calls).toHaveLength(1);
});

function single(
  apply?: Promise<unknown>,
  offline = false,
  localPages = 12,
  localTitle = "(C101) [社团] 合成甲【版】 (原作)（附注）",
  failBlock = false,
  disabled: string[] = [],
) {
  const requests: { name: string; args: unknown }[] = [];
  mockIPC((name, payload) => {
    const args = (payload as { args: { provider: string } })?.args;
    switch (name) {
      case "online_settings_get":
        return { enabled: !offline };
      case "offline_packs_list":
        return [{ id: "offline_eh", installed: offline }];
      case "work_get":
        return {
          card: {
            id: 1,
            title: localTitle,
            pageCount: localPages,
          },
          tags: ["author", "circle", "ip", "language", "personal"].map(
            (namespace) => ({ tag: { namespace, name: "合成" + namespace } }),
          ),
        };
      case "plugins_list":
        return {
          onlineEnabled: !offline,
          plugins: ["eh", "chaika", "hitomi", "offline_eh"].map((id, i) => ({
            id,
            name: ["E-Hentai", "Chaika", "Hitomi", "离线数据包 (E-Hentai)"][i],
            offline: i === 3,
            enabled: !disabled.includes(id),
            supportsSearch: true,
            supportsDirectLookup: true,
            allowedHosts: [id + ".example"],
          })),
        };
      case "metadata_refs_list":
        return [{ provider: "chaika", externalId: "32", extraJson: null }];
      default:
        requests.push({ name, args });
    }
    if (name === "online_tags_map_set" && failBlock)
      throw {
        code: "internal",
        message: "屏蔽写入失败",
        detail: null,
        retryable: false,
      };
    if (name === "metadata_apply") return apply;
    if (name === "metadata_search")
      return {
        errors: [{ provider: "eh", code: "region_blocked", message: "失败" }],
        candidates: [
          {
            provider: offline ? "offline_eh" : "chaika",
            externalId: "22",
            extraJson: null,
            title: "合成候选",
            titleJpn: "架空の物語",
            category: "Manga",
            language: "japanese",
            tagsPreview: [
              ...Array.from({ length: 8 }, (_, i) => "misc:" + i),
              "artist:sample",
              "group:sample",
              "parody:sample",
            ],
            pageCount: 13,
            pageMatch: "near",
            relatedProviders: ["hitomi"],
          },
          ...[12, null, 0].map((pageCount, i) => ({
            provider: offline ? "offline_eh" : "chaika",
            externalId: String(23 + i),
            extraJson: null,
            title: "同题" + i,
            titleJpn: "同题" + i,
            tagsPreview: [],
            pageCount,
            pageMatch:
              pageCount === null
                ? "unknown"
                : pageCount === 0
                  ? "different"
                  : "exact",
            relatedProviders: [],
          })),
        ],
      };
    if (name === "metadata_preview")
      return {
        provider: args.provider,
        externalId: "22",
        extraJson: null,
        title: "合成详情",
        pageCount: 12,
        tags: ["new", "new", "existing", "skipped", "rejected", "pending"].map(
          (status, i) => ({
            name: "标签" + i,
            rawTag:
              offline && i === 3
                ? " temp name "
                : offline && i === 4
                  ? " artist : a:b "
                  : "artist:" + i,
            reason: offline && i === 3 ? "不导入" : "",
            status,
            defaultSelected: i < 2,
            provider: args.provider,
          }),
        ),
      };
  });
  render(<OnlineLookup ids={[1]} />);
  return requests;
}
test.each([
  ["[组] （标题）", "（标题）"],
  ["【标题】", "【标题】"],
  ["（展会）甲 (中) 乙 (注)", "甲 (中) 乙"],
  ["(展会（届次）) 甲 (中) 乙 （原作(附注)） (版)", "甲 (中) 乙"],
  ["(展会) 甲 (未闭合", "甲 (未闭合"],
])("清洗搜索词保留有效标题 %s", async (title, expected) => {
  single(undefined, false, 12, title);
  await click("在线查找");
  expect(await screen.findByDisplayValue(expected)).toBeTruthy();
});
test("本地参考展示原始标题、页数和四类已有标签，搜索只发送清理后的标题", async () => {
  const calls = single();
  await click("在线查找");
  const local = within(await screen.findByRole("region", { name: "本地参考" }));
  expect(local.getByText("合成甲").tagName).toBe("STRONG");
  fireEvent.click(local.getByText("完整标题"));
  for (const text of [
    "(C101) [社团] 合成甲【版】 (原作)（附注）",
    "本地参考 · 12 页",
    "作者 合成author",
    "社团 合成circle",
    "原作 合成ip",
    "语言 合成language",
  ]) {
    expect(local.getByText(text)).toBeTruthy();
  }
  expect(local.queryByText(/personal/)).toBeNull();
  expect(calls).toEqual([]);
  await click("搜索");
  await screen.findByText("合成候选");
  expect(calls[0].args).toEqual({
    workId: 1,
    query: "合成甲",
    providers: ["eh", "chaika", "hitomi"],
  });
});
test("候选对照日文标题、页差、来源和优先标签，省略同名副标题", async () => {
  single();
  await click("在线查找");
  await click("搜索");
  const card = within(await screen.findByRole("button", { name: /合成候选/ }));
  for (const text of [
    "架空の物語",
    "13 页 · 差 1 页",
    "Manga",
    "japanese",
    "Chaika",
    "关联来源 Hitomi",
    "artist:sample",
    "group:sample",
    "parody:sample",
  ]) {
    expect(card.getByText(text)).toBeTruthy();
  }
  expect(card.getByText(/chaika\.example.*#22/)).toBeTruthy();
  expect(card.getAllByText(/^misc:/)).toHaveLength(5);
  expect(screen.getByText("同题0")).toBeTruthy();
  expect(screen.getByText("12 页 · 页数一致")).toBeTruthy();
  for (const title of ["同题1", "同题2"]) {
    const unknown = within(
      screen.getByRole("button", { name: new RegExp(title) }),
    );
    expect(unknown.getByText("未知页数")).toBeTruthy();
  }
});
test("本地页数未知时只显示候选页数", async () => {
  single(undefined, false, 0);
  await click("在线查找");
  expect(await screen.findByText("本地参考 · 未知页数")).toBeTruthy();
  await click("搜索");
  const card = within(await screen.findByRole("button", { name: /合成候选/ }));
  expect(card.getByText("13 页")).toBeTruthy();
  expect(card.queryByText(/差 \d+ 页|页数一致/)).toBeNull();
});
async function offlinePreview(failBlock = false) {
  const calls = single(Promise.resolve({}), true, 12, undefined, failBlock);
  await click("离线查找");
  await screen.findByText(/本地，不联网/);
  await click("搜索");
  await click("合成候选");
  await screen.findByText("Tag 差异预览");
  return calls;
}

test("离线屏蔽和撤销仅写本地偏好，确认导入排除屏蔽项", async () => {
  const calls = await offlinePreview();
  const press = async (name: string) =>
    fireEvent.click(await screen.findByRole("button", { name }));
  const box = screen.getByLabelText<HTMLInputElement>("标签0");
  const row = within(box.closest<HTMLElement>(".metadata-tag")!);
  expect(row.getByRole("button").closest("label")).toBeNull();
  await press("屏蔽 标签0");
  await row.findByText("不导入");
  expect(box.checked).toBe(false);
  expect(box.disabled).toBe(true);
  await press("取消屏蔽 标签0");
  await row.findByText("新增");
  expect(box.checked).toBe(true);
  await press("取消屏蔽 标签3");
  await screen.findByRole("button", { name: "屏蔽 标签3" });
  expect(screen.getByLabelText<HTMLInputElement>("标签3").disabled).toBe(false);
  await press("屏蔽 标签4");
  await press("取消屏蔽 标签4");
  await screen.findByText("已拒绝/忽略");
  await press("屏蔽 标签1");
  await screen.findByRole("button", { name: "取消屏蔽 标签1" });
  await click("确认导入");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(calls.map((c) => c.name)).toEqual([
    "metadata_search",
    "metadata_preview",
    ...Array(6).fill("online_tags_map_set"),
    "metadata_apply",
  ]);
  const args = {
    namespace: "artist",
    raw: "0",
    target: null,
    namespaceOverride: null,
  };
  expect(calls[2].args).toEqual({ ...args, action: "skip" });
  expect(calls[3].args).toEqual({ ...args, action: "clear" });
  expect(calls[4].args).toMatchObject({
    namespace: "temp",
    raw: "temp name",
    action: "clear",
  });
  expect(calls[5].args).toMatchObject({ namespace: "artist", raw: "a:b" });
  expect(calls[8].args).toMatchObject({ tags: [{ rawTag: "artist:0" }] });
});

test("屏蔽失败保留选择和操作", async () => {
  await offlinePreview(true);
  fireEvent.click(screen.getByRole("button", { name: "屏蔽 标签0" }));
  await screen.findByText("屏蔽写入失败");
  expect(screen.getByLabelText<HTMLInputElement>("标签0").checked).toBe(true);
  screen.getByRole("button", { name: "屏蔽 标签0" });
});

test("关闭联网时仅用已安装的离线数据包查标", async () => {
  const calls = single(Promise.resolve({}), true);
  await click("离线查找");
  await screen.findByText(/本地，不联网/);
  await click("搜索");
  await click("合成候选");
  await screen.findByText("Tag 差异预览");
  await click("确认导入");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(calls.map((c) => c.name)).toEqual([
    "metadata_search",
    "metadata_preview",
    "metadata_apply",
  ]);
  expect(calls[0].args).toMatchObject({ providers: ["offline_eh"] });
  expect(calls[2].args).toMatchObject({
    provider: "offline_eh",
    tags: [{ rawTag: "artist:0" }, { rawTag: "artist:1" }],
  });
});
test("打开不联网，搜索前展示目标和清理后的标题，一源 451 不影响其他候选", async () => {
  const calls = single();
  await click("在线查找");
  await screen.findByText(/eh\.example.*chaika\.example.*合成甲/);
  expect(screen.getByDisplayValue("合成甲")).toBeTruthy();
  expect(calls).toEqual([]);
  await click("搜索");
  await screen.findByText(/E-Hentai.*451/);
  expect(calls).toEqual([
    {
      name: "metadata_search",
      args: {
        workId: 1,
        query: "合成甲",
        providers: ["eh", "chaika", "hitomi"],
      },
    },
  ]);
  await click("合成候选");
  await screen.findByText("Tag 差异预览");
  expect(calls[1].args).toMatchObject({
    externalId: "22",
    provider: "chaika",
    directInput: null,
  });
  const back = screen.getByRole("button", { name: "返回" });
  expect(back.title).toBe("返回");
  expect(back.querySelector("svg")).toBeTruthy();
  fireEvent.click(back);
  expect(await screen.findByText("合成候选")).toBeTruthy();
});
test.each(["hitomi", "chaika"])(
  "直查 %s，确认时只提交选中项",
  async (provider) => {
    const calls = single();
    await click("在线查找");
    await click("按编号/链接直查");
    fireEvent.change(screen.getByLabelText("直查来源"), {
      target: { value: provider },
    });
    fireEvent.change(screen.getByLabelText("编号或链接"), {
      target: { value: "22" },
    });
    expect(
      screen.getByText(new RegExp(provider + "\\.example.*22")),
    ).toBeTruthy();
    expect(calls).toHaveLength(0);
    await click("直查");
    await screen.findByText("Tag 差异预览");
    expect(calls[0].args).toMatchObject({
      provider,
      directInput: "22",
      externalId: null,
    });
    expect(screen.getAllByText("新增")).toHaveLength(2);
    expect(screen.queryByRole("button", { name: /屏蔽 标签3/ })).toBeNull();
    for (const s of ["已有", "不导入", "已拒绝/忽略", "已在待确认"])
      expect(screen.getByText(s)).toBeTruthy();
    expect(
      screen.getAllByText(new RegExp("来自 " + provider, "i")),
    ).toHaveLength(6);
    fireEvent.click(screen.getByLabelText("标签1"));
    expect(calls).toHaveLength(1);
    await click("确认导入");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(calls[1]).toEqual({
      name: "metadata_apply",
      args: {
        workId: 1,
        provider,
        externalId: "22",
        extraJson: null,
        tags: [{ rawTag: "artist:0" }],
      },
    });
  },
);
test("确认导入尚未完成时关闭操作无效", async () => {
  let resolveApply: (value: unknown) => void = () => undefined;
  const promise = new Promise((resolve) => {
    resolveApply = resolve;
  });
  const calls = single(promise);
  await click("在线查找");
  await click("重新预览");
  await screen.findByText("Tag 差异预览");
  await click("确认导入");
  expect(calls[1].name).toBe("metadata_apply");
  expect(
    screen.getByRole<HTMLButtonElement>("button", { name: "取消" }).disabled,
  ).toBe(true);
  const dialog = screen.getByRole("dialog");
  fireEvent.click(dialog);
  expect(screen.getByRole("dialog")).toBe(dialog);
  resolveApply({});
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});
test("关联来源需手动重新预览", async () => {
  const calls = single();
  await click("在线查找");
  await click("重新预览");
  await screen.findByText("Tag 差异预览");
  expect(calls).toEqual([
    {
      name: "metadata_preview",
      args: {
        workId: 1,
        provider: "chaika",
        externalId: "32",
        extraJson: null,
        directInput: null,
      },
    },
  ]);
});

test("批量手选多个画廊，确认后继续下一项", async () => {
  const calls = setup(true, false, [
    candidate,
    { ...candidate, gid: 4000000002, title: "合成乙", pages: 14 },
  ]);
  await click("在线查找");
  await click("按标题搜索");
  await click("搜索");
  const radios = await screen.findAllByRole("radio");
  const apply = screen.getByText("使用") as HTMLButtonElement;
  expect(apply.disabled).toBe(true);
  fireEvent.click(radios[1]);
  expect(calls).toHaveLength(1);
  fireEvent.click(apply);
  await screen.findByText("已处理 1 / 4");
  expect(calls[1].link).toContain("/4000000002/");
});

test.each([true, "451"] as const)(
  "批量搜索失败可改贴链接 %s",
  async (failed) => {
    const calls = setup(true, failed);
    await click("在线查找");
    await click("按标题搜索");
    await click("搜索");
    await screen.findByText(failed === "451" ? /HTTP 451/ : /搜索失败/);
    await click("粘贴链接");
    const link = "https://exhentai.org/g/4000000001/abcde00001/";
    fireEvent.change(screen.getByLabelText("画廊链接"), {
      target: { value: link },
    });
    await click("使用");
    await screen.findByText("已处理 1 / 4");
    expect(calls[1].link).toBe(link);
  },
);

test("预览 cancel 恢复列表和滚动位置，再次 cancel 关闭", async () => {
  const calls = single();
  await click("在线查找");
  await click("搜索");
  await screen.findByText("合成候选");
  const dialog = screen.getByRole("dialog");
  dialog.scrollTop = 75;
  await click("合成候选");
  await screen.findByText("Tag 差异预览");
  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  expect(await screen.findByText("合成候选")).toBeTruthy();
  expect(dialog.scrollTop).toBe(75);
  expect(calls.map((c) => c.name)).toEqual([
    "metadata_search",
    "metadata_preview",
  ]);
  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("重开复用搜索词和候选，手动搜索刷新", async () => {
  const calls = single();
  await click("在线查找");
  fireEvent.change(await screen.findByDisplayValue("合成甲"), {
    target: { value: "合成乙" },
  });
  await click("搜索");
  await screen.findByText("合成候选");
  await click("取消");
  await click("在线查找");
  await screen.findByText("合成候选");
  expect(screen.getByDisplayValue("合成乙")).toBeTruthy();
  expect(calls).toHaveLength(1);
  await click("搜索");
  await waitFor(() => expect(calls).toHaveLength(2));
});

test("重开过滤停用来源的候选和错误", async () => {
  const disabled: string[] = [];
  const calls = single(undefined, false, 12, "合成甲", false, disabled);
  await click("在线查找");
  await click("搜索");
  await screen.findByText("合成候选");
  await click("取消");
  disabled.push("eh", "chaika");
  await click("在线查找");
  await screen.findByText(/没有候选/);
  expect(screen.queryByText("合成候选")).toBeNull();
  expect(screen.queryByText(/451/)).toBeNull();
  expect(calls).toHaveLength(1);
});
