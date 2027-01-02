import { trialVersion } from "./displayVersion";
import { samplePrefix } from "../mocks/desktop";
import { prefKey } from "../state/preferenceKeys";
import { createLibraryMock } from "../mocks/libraryMock";
import { FeedbackContext } from "../state/feedback";
import { buildPerfSummary, countPerf, resetPerfStats } from "../state/perfDiag";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import {
  commands,
  type GlossSettings,
  type IpcError,
  type Settings,
} from "../ipc";
import {
  defaultListColumns,
  uiPrefValues,
  useUiPref,
  writeUiPref,
  type PrefName,
} from "../state/uiPrefs";
import { SettingsSearch } from "./SettingsSearch";
import { SettingsPage } from "./SettingsPage";

const initial: Settings = {
  scanThreads: null,
  thumbThreads: 4,
  watchQuietSecs: 3,
  thumbSize: 256,
  thumbQuality: 80,
  heartRatings: [6, 8, 10],
  logLevel: "info",
  suggestAutoAccept: ["ip"],
};

const notify = vi.fn(),
  report = vi.fn();
function mount(
  set: (args: Settings) => Settings = (args) => args,
  onReset = vi.fn(),
  loadGloss: () => GlossSettings | Promise<GlossSettings> = () => ({
    enabled: false,
    source: "dictionary",
  }),
) {
  let effective = initial;
  let missing = 3;
  const invoke = vi.fn((name: string, payload?: unknown) => {
    if (name === "roots_list")
      return missing ? [{ missingCount: 1 }, { missingCount: 2 }] : [];
    if (name === "roots_prune_missing") {
      missing = 0;
      return { editionsRemoved: 3, worksRemoved: 2 };
    }
    if (name === "gloss_settings_get") return loadGloss();
    if (name === "gloss_settings_set")
      return (payload as { args: unknown }).args;
    if (name === "ads_settings") return { enabled: true, signatures: [] };
    if (name === "settings_get") return effective;
    if (name === "settings_set") {
      effective = set((payload as { args: Settings }).args);
      return effective;
    }
  });
  mockIPC(invoke, { shouldMockEvents: true });
  const result = render(
    <FeedbackContext.Provider
      value={{ notify, report, mountToasts: () => () => {} }}
    >
      <SettingsPage onReset={onReset} />
    </FeedbackContext.Provider>,
  );
  return { ...result, invoke, onReset };
}

afterEach(() => {
  cleanup();
  clearMocks();
  localStorage.clear();
});

test("预加载只列五项，旧秒数回显为自定义，有效输入即时保存", async () => {
  const key = "benzi.ui.detail.preloadSeconds";
  localStorage.setItem(key, "10");
  mount();
  const select = await screen.findByRole<HTMLSelectElement>("combobox", {
    name: "详情页预加载缩略图",
  });
  expect(Array.from(select.options, (option) => option.text)).toEqual([
    "立刻加载",
    "永不加载",
    "3 秒",
    "5 秒",
    "自定义",
  ]);
  const label = "自定义预加载秒数";
  expect(select.value).toBe("custom");
  expect(screen.getByLabelText<HTMLInputElement>(label).value).toBe("10");
  for (const value of ["-1", "0", "3", "5"]) {
    fireEvent.change(select, { target: { value } });
    expect(localStorage.getItem(key)).toBe(value);
    expect(screen.queryByLabelText(label)).toBeNull();
  }
  fireEvent.change(select, { target: { value: "custom" } });
  for (const [value, saved] of [
    ["", "10"],
    ["3", "3"],
    ["30", "30"],
    ["300", "300"],
    ["301", "300"],
    ["0", "300"],
    ["1.5", "300"],
  ]) {
    fireEvent.change(screen.getByLabelText(label), { target: { value } });
    expect(localStorage.getItem(key)).toBe(saved);
  }
  expect(localStorage.getItem(key)).toBe("300");
  fireEvent.blur(screen.getByLabelText(label));
  expect(screen.getByLabelText<HTMLInputElement>(label).value).toBe("300");
  fireEvent.change(screen.getByLabelText(label), { target: { value: "5" } });
  fireEvent.blur(screen.getByLabelText(label));
  expect(select.value).toBe("5");
  expect(screen.queryByLabelText(label)).toBeNull();
});

test("确认后清理全部根目录并刷新失效数", async () => {
  const { invoke } = mount();
  fireEvent.click(await screen.findByText("清理（3）"));
  const dialog = within(screen.getByRole("dialog"));
  expect(dialog.getByText(/从索引中移除 3 条/)).toBeTruthy();
  fireEvent.click(dialog.getByRole("button", { name: "取消" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(
    invoke.mock.calls.some(([name]) => name === "roots_prune_missing"),
  ).toBe(false);
  fireEvent.click(screen.getByText("清理（3）"));
  fireEvent.click(screen.getByText("确认清理"));
  expect(
    (await screen.findByText("没有失效记录")).hasAttribute("disabled"),
  ).toBe(true);
  expect(invoke).toHaveBeenCalledWith("roots_prune_missing", {
    args: { rootId: null },
  });
  expect(notify).toHaveBeenCalledWith(
    "已清理 3 条失效记录，后台正在清理对应缩略图",
  );
});

test("预览清理未登记根目录为无操作，只删除失效记录", async () => {
  mockIPC(createLibraryMock(20), { shouldMockEvents: true });
  const before = await commands.rootsList();
  const affected = before.find((root) => root.missingCount > 0)!;
  const unchanged = before.find((root) => root.id !== affected.id)!;
  const none = { editionsRemoved: 0, worksRemoved: 0 };
  expect(await commands.rootsPruneMissing({ rootId: -1 })).toEqual(none);
  expect(await commands.rootsPruneMissing({ rootId: unchanged.id })).toEqual(
    none,
  );
  expect(await commands.rootsList()).toEqual(before);
  expect(await commands.rootsPruneMissing({ rootId: affected.id })).toEqual({
    editionsRemoved: affected.missingCount,
    worksRemoved: affected.missingCount,
  });
  expect(await commands.rootsList()).toEqual(
    before.map((root) =>
      root.id === affected.id
        ? {
            ...root,
            missingCount: 0,
            editionCount: root.editionCount - root.missingCount,
          }
        : root,
    ),
  );
  expect(
    (await commands.libraryCards({ ids: [1, 19] })).map(({ id }) => id),
  ).toEqual([1]);
});
const fields = [
  ["app.autoCheckUpdate", "启动时自动检查更新", null, "false"],
  ["sharpCorners", "FCK 圆角", null, "true"],
  ["hideMissing", "隐藏失效文件", null, "true"],
  ["settings.treeStyle", "分组引导线缩进", null, "false"],
  ["diag.perfEnabled", "本地性能诊断", null, "true"],
  ["theme", "主题", "浅色", "light"],
  ["accent", "主题色", "薄荷绿", "#50BBA7"],
  ["surfaceStyle", "外观材质", "云母玻璃", "mica"],
  ["closeAction", "关闭窗口时", "最小化到托盘", "tray"],
  ["edition.confirmDelete", "移到回收站前确认", null, "false"],
  ["ads.confirmDelete", "删除广告页前确认", null, "false"],
  ["duplicates.confirmDelete", "删除重复作品前确认", null, "false"],
  ["duplicates.size", "对比缩略图大小", "大", "large"],
  ["coverFit", "封面显示方式", "完整", "contain"],
  ["display.titleOnly", "净化标题（隐藏括号内 Tag）", null, "true"],
  ["display.fullTitles", "显示完整标题", null, "true"],
  ["search.expandIp", "搜索包括关联原作", null, "false"],
  ["display.katakanaGloss", "片假名终结者", null, "true"],
  ["gridDensity", "封面密度", "8", "8"],
  ["reader.direction", "阅读方向", "从右到左", "rtl"],
  ["reader.fit", "适应方式", "适应宽度", "width"],
  ["reader.spread", "页面布局", "双页", "double"],
  ["reader.coverAlone", "封面单独", null, "false"],
  ["reader.animation", "翻页动画", null, "false"],
  ["reader.sideButtons", "鼠标侧键", "翻页", "page"],
  ["reader.showAds", "显示广告页", null, "true"],
  ["reader.pinned", "固定工具栏", null, "true"],
] as const;

function SharedControl({ name }: { name: PrefName }) {
  const [value, setValue] = useUiPref(name);
  return (
    <button
      type="button"
      aria-label={name}
      onClick={() => setValue(uiPrefValues[name][0])}
    >
      {value}
    </button>
  );
}

test("遍历界面偏好键，设置控件立即写入并与其他使用同一偏好的控件双向同步", async () => {
  localStorage.setItem("benzi.ui.reader.hideTitleBar", "true");
  const { container, invoke } = mount();
  screen.getByText("片假名释义来自 JMdict（EDRDG），CC BY-SA 4.0");
  screen.getByText(
    "在标题里的片假名上方用小字标出英文意思，只用于显示，不影响 Tag 和搜索。",
  );
  await screen.findByRole("heading", { name: "日志" });
  expect(screen.queryByText("阅读时隐藏窗口标题栏")).toBeNull();
  const keys = Object.keys(uiPrefValues).filter(
    (key) => key !== "filterBarOpen" && key !== "sidebar.collapsed",
  );
  expect(
    Array.from(container.querySelectorAll("[data-pref]"), (node) =>
      node.getAttribute("data-pref"),
    ).sort(),
  ).toEqual([...keys, "listColumns"].sort());
  expect(fields.map(([key]) => key).sort()).toEqual(keys.sort());
  render(
    <>
      {fields.map(([key]) => (
        <SharedControl key={key} name={key} />
      ))}
    </>,
  );
  for (const [key, label, option, value] of fields) {
    const control = option
      ? within(
          screen.getByRole("group", { name: label }),
        ).getByRole<HTMLInputElement>("radio", { name: option })
      : screen.getByRole("switch", { name: label });
    fireEvent.click(control);
    if (key === "display.katakanaGloss")
      await waitFor(() =>
        expect(localStorage.getItem(prefKey(key))).toBe(value),
      );
    expect(localStorage.getItem(prefKey(key))).toBe(value);
    const shared = screen.getByRole("button", { name: key });
    expect(shared.textContent).toBe(value);
    fireEvent.click(shared);
    if (control instanceof HTMLInputElement)
      expect(control.checked).toBe(false);
    else
      expect(control.getAttribute("aria-checked")).toBe(
        String(value === "false"),
      );
    expect(localStorage.getItem(prefKey(key))).toBe(uiPrefValues[key][0]);
  }
  await screen.findByRole("heading", { name: "日志" });
  const groups = [
    "常规",
    "资料库显示",
    "阅读器",
    "在线 Tag",
    "离线作品数据包",
    "跨端访问",
    "备份",
    "广告页",
    "资料库",
    "文件夹评分",
    "扫描与封面",
    "日志",
    "关于与更新",
  ];
  expect(screen.getAllByRole("heading", { level: 3 })).toEqual(
    groups.map((name) => screen.getByRole("heading", { name, level: 3 })),
  );
  expect(invoke.mock.calls.map(([name]) => name)).toEqual([
    "online_settings_get",
    "plugins_list",
    "offline_packs_list",
    "remote_status",
    "backup_settings",
    "roots_list",
    "gloss_settings_get",
    "settings_get",
    "ads_settings",
    "gloss_settings_set",
  ]);
});

test("注音来源兜底为 Google，保留已保存的离线来源并支持切换和清缓存", async () => {
  let resolve!: (value: GlossSettings) => void;
  const pending = new Promise<GlossSettings>((done) => {
    resolve = done;
  });
  const { invoke } = mount(undefined, undefined, () => pending);
  const select = screen.getByRole<HTMLSelectElement>("combobox", {
    name: "注音来源",
  });
  expect(select.value).toBe("google");
  expect(select.disabled).toBe(true);
  resolve({ enabled: false, source: "dictionary" });
  await waitFor(() => expect(select.value).toBe("dictionary"));
  const toggle = screen.getByRole("switch", { name: "片假名终结者" });
  fireEvent.click(toggle);
  await waitFor(() => expect(select.disabled).toBe(false));
  fireEvent.change(select, { target: { value: "google" } });
  await screen.findByText(
    "只把标题里的片假名词发给 Google 翻译，查过的词保存在本机，不会重复发送。没有网络时改用本地词典。",
  );
  expect(invoke).toHaveBeenCalledWith("gloss_settings_set", {
    args: { enabled: true, source: "google" },
  });
  click("清除注音缓存");
  await waitFor(() => expect(select.disabled).toBe(false));
  expect(invoke.mock.calls.some(([name]) => name === "gloss_cache_clear")).toBe(
    true,
  );
  fireEvent.click(toggle);
  await waitFor(() =>
    expect(toggle.getAttribute("aria-checked")).toBe("false"),
  );
  expect(select.disabled).toBe(true);
  expect(invoke).toHaveBeenCalledWith("gloss_settings_set", {
    args: { enabled: false, source: "google" },
  });
});
test("恢复界面偏好等待读取注音设置，关闭注音并保留来源", async () => {
  let resolve!: (value: GlossSettings) => void;
  const pending = new Promise<GlossSettings>((done) => {
    resolve = done;
  });
  const { invoke, onReset } = mount(undefined, undefined, () => pending);
  const reset = screen.getByRole<HTMLButtonElement>("button", {
    name: "恢复界面偏好默认值",
  });
  expect(reset.disabled).toBe(true);
  resolve({ enabled: true, source: "google" });
  await waitFor(() => expect(reset.disabled).toBe(false));
  fireEvent.click(reset);
  click("恢复默认值");
  await waitFor(() => expect(onReset).toHaveBeenCalledOnce());
  expect(invoke).toHaveBeenCalledWith("gloss_settings_set", {
    args: { enabled: false, source: "google" },
  });
});
test("恢复界面偏好时同步关闭后端注音", async () => {
  writeUiPref("display.katakanaGloss", "true");
  const { invoke, onReset } = mount();
  await screen.findByRole("heading", { name: "日志" });
  click("恢复界面偏好默认值");
  click("恢复默认值");
  await waitFor(() => expect(onReset).toHaveBeenCalledOnce());
  expect(invoke).toHaveBeenCalledWith("gloss_settings_set", {
    args: { enabled: false, source: "dictionary" },
  });
  expect(
    localStorage.getItem(samplePrefix + "display.katakanaGloss"),
  ).toBeNull();
});
test("设置组收起和展开写入偏好，重新挂载后保留，开关保留可访问状态且无文字", async () => {
  const { unmount } = mount();
  const toggle = () => screen.getByRole("button", { name: "阅读器" });
  const switchControl = () => screen.getByRole("switch", { name: "翻页动画" });
  await screen.findByRole("heading", { name: "日志" });
  expect(switchControl().textContent).toBe("");
  expect(switchControl().getAttribute("aria-checked")).toBe("true");
  fireEvent.click(switchControl());
  expect(switchControl().getAttribute("aria-checked")).toBe("false");
  fireEvent.click(toggle());
  expect(toggle().getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByRole("switch", { name: "翻页动画" })).toBeNull();
  expect(localStorage.getItem("benzi.ui.settings.expanded")).toBe(
    '{"reader":false}',
  );
  unmount();
  mount();
  await screen.findByRole("heading", { name: "日志" });
  expect(toggle().getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(toggle());
  expect(toggle().getAttribute("aria-expanded")).toBe("true");
  expect(switchControl().getAttribute("aria-checked")).toBe("false");
  expect(localStorage.getItem("benzi.ui.settings.expanded")).toBe(
    '{"reader":true}',
  );
});

function change(name: string, value: string) {
  fireEvent.change(screen.getByLabelText(name), { target: { value } });
}

function click(name: string) {
  fireEvent.click(screen.getByRole("button", { name }));
}

function inputValue(name: string) {
  return screen.getByLabelText<HTMLInputElement>(name).value;
}

function enter(name: string) {
  fireEvent.keyDown(screen.getByLabelText(name), { key: "Enter" });
}

test("读取设置失败时仍可打开日志文件夹", async () => {
  const invoke = vi.fn((name: string) => {
    if (name === "settings_get")
      throw {
        code: "database",
        message: "示例设置读取失败",
        detail: null,
        retryable: false,
      } satisfies IpcError;
  });
  mockIPC(invoke, { shouldMockEvents: true });
  render(<SettingsPage onReset={() => {}} />);
  await screen.findByRole("alert");
  click("打开日志文件夹");
  expect(invoke.mock.calls.map(([name]) => name)).toContain("app_open_logs");
});

test("资料库索引副本开关默认关闭，可保存开启和关闭", async () => {
  const { invoke } = mount();
  const label = "在资料库中保存索引副本";
  const toggle = await screen.findByRole("switch", { name: label });
  expect(screen.getByRole("heading", { name: "资料库" })).toBeTruthy();
  expect(toggle.getAttribute("aria-checked")).toBe("false");
  expect(
    document.getElementById(toggle.getAttribute("aria-describedby")!)
      ?.textContent,
  ).toBe(
    "在每个根目录下建隐藏文件夹 .benzi 保存评分、Tag 和指纹。数据目录丢失后重新添加根目录时可以恢复。这是程序唯一会写入资料库的地方。打开后会立即写入，可以在『根目录』页看到每个根目录的保存时间。",
  );

  expect(screen.queryByRole("button", { name: "保存" })).toBeNull();
  for (const libraryIndexCopy of [true, false]) {
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-checked")).toBe(String(libraryIndexCopy));
    await screen.findByText("已保存");
    expect(invoke).toHaveBeenLastCalledWith("settings_set", {
      args: { ...initial, libraryIndexCopy },
    });
  }
});

test("保存发送完整设置，显示后端生效值，错误标在对应项且还原到生效值", async () => {
  const set = vi.fn((args: Settings) => ({ ...args, thumbThreads: 6 }));
  const { invoke } = mount(set);
  await screen.findByLabelText("扫描线程数");
  change("扫描线程数", "8");
  change("封面线程数", "");
  change("监控静默秒数", "5");
  enter("监控静默秒数");
  change("1 颗心对应分数", "7");
  fireEvent.blur(screen.getByLabelText("1 颗心对应分数"));
  change("日志级别", "debug");
  await waitFor(() => expect(set).toHaveBeenCalledTimes(5));
  expect(set.mock.calls[1]?.[0]).toMatchObject({
    scanThreads: 8,
    thumbThreads: null,
  });
  expect(invoke).toHaveBeenCalledWith("settings_set", {
    args: {
      ...initial,
      scanThreads: 8,
      thumbThreads: 6,
      watchQuietSecs: 5,
      heartRatings: [7, 8, 10],
      logLevel: "debug",
    },
  });
  expect(inputValue("封面线程数")).toBe("6");
  set.mockImplementationOnce(() => {
    throw {
      code: "invalid_argument",
      message: "示例设置拒绝",
      detail: "thumbs.threads",
      retryable: false,
    } satisfies IpcError;
  });
  change("封面线程数", "7");
  await screen.findByText("示例设置拒绝");
  expect(inputValue("扫描线程数")).toBe("8");
  expect(
    screen.getByLabelText("封面线程数").getAttribute("aria-describedby"),
  ).toBe("thumbThreads-error");
  expect(document.getElementById("thumbThreads-error")?.textContent).toBe(
    "示例设置拒绝",
  );
  expect(
    screen.getByLabelText("扫描线程数").getAttribute("aria-invalid"),
  ).toBeNull();
  expect(inputValue("封面线程数")).toBe("6");
  change("封面线程数", "9");
  expect(screen.queryByRole("alert")).toBeNull();
  await waitFor(() => expect(set).toHaveBeenCalledTimes(7));
});

test("保存写入后返回错误时，显示对应项错误并同步重读的实际值", async () => {
  let effective = initial;
  const invoke = vi.fn((name: string) => {
    if (name === "ads_settings") return { enabled: true, signatures: [] };
    if (name === "settings_get") return effective;
    if (name === "settings_set") {
      effective = { ...initial, scanThreads: 8, watchQuietSecs: 7 };
      throw {
        code: "io",
        message: "示例监控更新失败",
        detail: "scan.watch_quiet_secs",
        retryable: false,
      } satisfies IpcError;
    }
  });
  mockIPC(invoke, { shouldMockEvents: true });
  render(<SettingsPage onReset={() => {}} />);
  await screen.findByLabelText("监控静默秒数");
  change("监控静默秒数", "5");
  enter("监控静默秒数");
  await screen.findByText("示例监控更新失败");
  expect(invoke.mock.calls.map(([name]) => name)).toEqual([
    "online_settings_get",
    "plugins_list",
    "offline_packs_list",
    "remote_status",
    "backup_settings",
    "roots_list",
    "gloss_settings_get",
    "settings_get",
    "ads_settings",
    "settings_get",
    "settings_set",
    "settings_get",
  ]);
  expect(inputValue("监控静默秒数")).toBe("7");
  expect(inputValue("扫描线程数")).toBe("8");
  expect(
    screen.getByLabelText("监控静默秒数").getAttribute("aria-describedby"),
  ).toBe("watchQuietSecs-error");
  expect(document.getElementById("watchQuietSecs-error")?.textContent).toBe(
    "示例监控更新失败",
  );
  expect(screen.queryByText("已保存")).toBeNull();
  change("监控静默秒数", "9");
  expect(document.getElementById("watchQuietSecs-error")).toBeNull();
});

test.each([
  ["封面尺寸", "512", { thumbSize: 512 }],
  ["封面质量", "95", { thumbQuality: 95 }],
])("修改%s保存前先确认，取消时不调用设置命令", async (field, value, patch) => {
  const set = vi.fn((args: Settings) => args);
  mount(set);
  await screen.findByLabelText(field);
  change(field, value);
  enter(field);
  expect(
    screen.getByRole("dialog", { name: "重新生成封面" }).textContent,
  ).toContain("所有封面会重新生成，可能需要几分钟。继续吗？");
  expect(set).not.toHaveBeenCalled();
  click("取消");
  expect(set).not.toHaveBeenCalled();
  expect(inputValue(field)).toBe(String(field === "封面尺寸" ? 256 : 80));
  change(field, value);
  fireEvent.blur(screen.getByLabelText(field));
  click("继续");
  await screen.findByText("已保存");
  expect(set).toHaveBeenCalledExactlyOnceWith({
    ...initial,
    ...patch,
  });
});

test("封面尺寸保存尚未返回时改回原值，仍确认并按顺序保存", async () => {
  const set = vi.fn((args: Settings) => args);
  mount(set);
  await screen.findByLabelText("封面尺寸");
  for (const value of ["512", "256"]) {
    change("封面尺寸", value);
    enter("封面尺寸");
    click("继续");
  }
  await screen.findByText("已保存");
  expect(set.mock.calls.map(([args]) => args.thumbSize)).toEqual([512, 256]);
  expect(inputValue("封面尺寸")).toBe("256");
});

test("恢复默认列独立生效，确认恢复界面偏好时只重置本库", async () => {
  writeUiPref("theme", "light");
  localStorage.setItem(samplePrefix + "listColumns", '["title"]');
  localStorage.setItem(samplePrefix + "libraryQuery", "{}");
  localStorage.setItem("benzi.ui.other", "old");
  localStorage.setItem("benzi.ui", "preserved");
  localStorage.setItem("unrelated", "preserved");
  const { invoke, onReset } = mount();
  await screen.findByRole("heading", { name: "日志" });
  const page = document.querySelector(".settings-page")!;
  expect(page.getAttribute("data-tree-style")).toBe("true");
  fireEvent.click(screen.getByRole("switch", { name: "分组引导线缩进" }));
  expect(page.getAttribute("data-tree-style")).toBe("false");
  expect(localStorage.getItem("benzi.ui.settings.treeStyle")).toBe("false");
  click("恢复默认列");
  expect(
    JSON.parse(localStorage.getItem(samplePrefix + "listColumns") ?? "null"),
  ).toEqual(defaultListColumns);
  expect(localStorage.getItem(samplePrefix + "theme")).toBe("light");
  const colors = within(screen.getByRole("group", { name: "主题色" }));
  expect(colors.getAllByRole("radio")).toHaveLength(7);
  fireEvent.click(colors.getByRole("radio", { name: "深邃紫" }));
  const surfaces = within(screen.getByRole("group", { name: "外观材质" }));
  expect(surfaces.getAllByRole("radio")).toHaveLength(4);
  for (const [name, value] of [
    ["云母玻璃", "mica"],
    ["亚克力玻璃", "acrylic"],
    ["柔光渐变", "gradient"],
    ["纯色", "solid"],
  ] as const) {
    fireEvent.click(surfaces.getByRole("radio", { name }));
    expect(localStorage.getItem("benzi.ui.surfaceStyle")).toBe(value);
  }
  click("恢复界面偏好默认值");
  click("取消");
  expect(localStorage.getItem("benzi.ui.other")).toBe("old");
  click("恢复界面偏好默认值");
  click("恢复默认值");
  expect(onReset).toHaveBeenCalledOnce();
  expect(
    surfaces.getByRole<HTMLInputElement>("radio", { name: "纯色" }).checked,
  ).toBe(true);
  expect(page.getAttribute("data-tree-style")).toBe("false");
  expect(
    colors.getByRole<HTMLInputElement>("radio", { name: "活力黄" }).checked,
  ).toBe(true);
  expect(Object.keys(localStorage).sort()).toEqual([
    "benzi.ui",
    "benzi.ui.other",
    "benzi.ui.settings.treeStyle",
    "benzi.ui.surfaceStyle",
    "unrelated",
  ]);
  expect(
    within(
      screen.getByRole("group", { name: "主题" }),
    ).getByRole<HTMLInputElement>("radio", { name: "深色" }).checked,
  ).toBe(true);
  expect(invoke.mock.calls.map(([name]) => name)).toEqual([
    "online_settings_get",
    "plugins_list",
    "offline_packs_list",
    "remote_status",
    "backup_settings",
    "roots_list",
    "gloss_settings_get",
    "settings_get",
    "ads_settings",
  ]);
});

test("数字编辑仅提交合法值，回车后失焦不重复提交", async () => {
  const set = vi.fn((args: Settings) => args);
  mount(set);
  const input = await screen.findByLabelText("监控静默秒数");
  change("监控静默秒数", "61");
  enter("监控静默秒数");
  expect(input.getAttribute("aria-invalid")).toBe("true");
  expect(screen.getByRole("alert").textContent).toContain("1–60");
  change("监控静默秒数", "6");
  expect(set).not.toHaveBeenCalled();
  enter("监控静默秒数");
  fireEvent.blur(input);
  await screen.findByText("已保存");
  expect(set).toHaveBeenCalledExactlyOnceWith({
    ...initial,
    watchQuietSecs: 6,
  });
  change("1 颗心对应分数", "2.1");
  enter("1 颗心对应分数");
  expect(screen.getByRole("alert").textContent).toContain("整数");
  expect(set).toHaveBeenCalledTimes(1);
});

test("四个子设置独立折叠，搜索临时展开并保留匹配行和父项", async () => {
  const { unmount } = mount();
  await screen.findByRole("switch", { name: "自动识别广告页" });
  const parents = [
    "片假名终结者",
    "自动识别广告页",
    "允许在线查找 Tag",
    "本地性能诊断",
  ];
  const toggles = parents.map((name) =>
    screen.getByRole("button", { name: "展开或收起" + name + "子设置" }),
  );
  for (const button of toggles) {
    expect(button.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(button);
    expect(
      document.getElementById(button.getAttribute("aria-controls")!)?.hidden,
    ).toBe(true);
  }
  for (const button of toggles) {
    expect(button.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(button);
    expect(button.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(button);
  }
  click("资料库显示");
  const search = (value: string) =>
    fireEvent.change(screen.getByRole("searchbox"), { target: { value } });
  search("注音缓存");
  expect(toggles[0].getAttribute("aria-expanded")).toBe("true");
  screen.getByRole("switch", { name: "片假名终结者" });
  screen.getByRole("button", { name: "清除注音缓存" });
  expect(screen.queryByRole("combobox", { name: "注音来源" })).toBeNull();
  search("片假名终结者");
  screen.getByRole("combobox", { name: "注音来源" });
  search("显示更多");
  const more = screen.getByRole("button", { name: "显示更多" });
  expect(
    more.closest(".settings-field-trailing")?.closest(".settings-sublist"),
  ).toBeTruthy();
  expect(
    toggles[1].closest(".settings-parent")?.querySelector(".settings-field"),
  ).toBeTruthy();
  expect(
    toggles[1]
      .closest(".settings-group")
      ?.querySelector(".settings-group-chevron"),
  ).toBeTruthy();
  expect(toggles[1].getAttribute("aria-expanded")).toBe("true");
  screen.getByRole("switch", { name: "自动识别广告页" });
  expect(
    screen.getByRole<HTMLButtonElement>("button", { name: "显示更多" })
      .disabled,
  ).toBe(true);
  expect(screen.queryByRole("button", { name: "检查全部作品" })).toBeNull();
  search("");
  expect(toggles[0].getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByRole("switch", { name: "片假名终结者" })).toBeNull();
  unmount();
  mount();
  await screen.findByRole("switch", { name: "自动识别广告页" });
  click("资料库显示");
  for (const name of parents) {
    const button = screen.getByRole("button", {
      name: "展开或收起" + name + "子设置",
    });
    expect(button.getAttribute("aria-expanded")).toBe("false");
  }
});

test("设置搜索聚焦、匹配名称说明和选项、全半角关键词、空状态与清空", async () => {
  mount();
  const input = screen.getByRole<HTMLInputElement>("searchbox", {
    name: "搜索设置",
  });
  fireEvent.keyDown(window, { ctrlKey: true, key: "f" });
  expect(document.activeElement).toBe(input);
  const search = (value: string) =>
    fireEvent.change(input, { target: { value } });
  search("主题");
  expect(screen.getByRole("group", { name: "主题" })).toBeTruthy();
  expect(screen.queryByRole("heading", { name: "资料库显示" })).toBeNull();
  search("配色");
  expect(screen.getByRole("group", { name: "主题" })).toBeTruthy();
  search("浅色");
  expect(screen.getByRole("group", { name: "主题" })).toBeTruthy();
  search("ＧｏＯＧｌＥ");
  expect(screen.getByRole("switch", { name: "片假名终结者" })).toBeTruthy();
  expect(screen.getByRole("combobox", { name: "注音来源" })).toBeTruthy();
  expect(screen.queryByText(/没有找到/)).toBeNull();
  search("日志");
  const logs = (await screen.findByRole("heading", { name: "日志" })).closest(
    ".settings-group",
  )!;
  expect(logs.querySelector(".settings-field[hidden]")).toBeNull();
  expect(screen.getByRole("switch", { name: "本地性能诊断" })).toBeTruthy();
  search("存放位置");
  expect(screen.getByRole("switch", { name: "本地性能诊断" })).toBeTruthy();
  search("无此设置");
  expect(screen.getByText("没有找到「无此设置」相关的设置")).toBeTruthy();
  fireEvent.keyDown(input, { key: "Escape" });
  expect(input.value).toBe("");
  expect(
    await screen.findByRole("heading", { name: "资料库显示" }),
  ).toBeTruthy();
});

test("全半角归一化后高亮原文完整字符", () => {
  const matches: Range[] = [];
  vi.stubGlobal(
    "Highlight",
    class {
      constructor(...ranges: Range[]) {
        matches.splice(0, matches.length, ...ranges);
      }
    },
  );
  vi.stubGlobal("CSS", { highlights: new Map() });
  try {
    render(
      <SettingsSearch>
        <section className="settings-group">
          <button className="settings-group-toggle">表示設定</button>
          <div className="settings-field">ｶﾞｲﾄﾞ設定</div>
        </section>
      </SettingsSearch>,
    );
    const input = screen.getByRole("searchbox");
    fireEvent.change(input, { target: { value: "ガイド" } });
    expect(matches.map(String)).toEqual(["ｶﾞｲﾄﾞ"]);
    fireEvent.change(input, { target: { value: "設定" } });
    expect(matches.map(String)).toEqual(["設定", "設定"]);
  } finally {
    cleanup();
    vi.unstubAllGlobals();
  }
});

test("复制匿名性能摘要提示成功或权限错误，重置清空计数", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  const original = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
  try {
    mount();
    await screen.findByRole("heading", { name: "日志" });
    fireEvent.click(screen.getByRole("switch", { name: "本地性能诊断" }));
    countPerf("cacheHits");
    click("复制匿名性能摘要");
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith("已复制匿名性能摘要"),
    );
    expect(JSON.parse(writeText.mock.calls[0][0]).counts.cacheHits).toBe(1);
    click("重置统计");
    expect(notify).toHaveBeenCalledWith("已重置性能统计");
    expect(JSON.parse(buildPerfSummary()).counts.cacheHits).toBe(0);
    writeText.mockRejectedValueOnce(new Error());
    click("复制匿名性能摘要");
    await waitFor(() =>
      expect(report).toHaveBeenCalledWith(
        new Error("复制匿名性能摘要失败，请检查剪贴板权限"),
      ),
    );
  } finally {
    if (original) Object.defineProperty(navigator, "clipboard", original);
    else Reflect.deleteProperty(navigator, "clipboard");
    cleanup();
    writeUiPref("diag.perfEnabled", "false");
    resetPerfStats();
  }
});

test("来源权限列出白名单，调整顺序并校验超时与代理，失败保留编辑", async () => {
  const mock = createLibraryMock(0);
  let failSave = true;
  const invoke = vi.fn<Parameters<typeof mockIPC>[0]>((name, args) => {
    if (name === "plugins_set_config" && failSave)
      throw { code: "invalid_argument", message: "合成错误" };
    return mock(name, args);
  });
  mockIPC(invoke, { shouldMockEvents: true });
  render(
    <FeedbackContext.Provider
      value={{ notify, report, mountToasts: () => () => {} }}
    >
      <SettingsPage onReset={() => {}} />
    </FeedbackContext.Provider>,
  );
  await screen.findByText("已关闭联网，不会向任何来源发请求");
  for (const domain of [
    "e-hentai.org",
    "api.e-hentai.org",
    "panda.chaika.moe",
    "ltn.gold-usergeneratedcontent.net",
  ]) {
    expect(
      screen.getByText(
        (_, el) => el?.tagName === "P" && el.textContent.includes(domain),
      ),
    ).toBeTruthy();
  }
  const search = (value: string) =>
    fireEvent.change(screen.getByRole("searchbox"), { target: { value } });
  click("展开或收起允许在线查找 Tag子设置");
  expect(screen.queryByRole("group", { name: "来源权限与优先级" })).toBeNull();
  search("上移 Hitomi");
  screen.getByRole("group", { name: "来源权限与优先级" });
  expect(screen.queryByRole("combobox", { name: "内容 Tag 上限" })).toBeNull();
  search("来源权限");
  screen.getByRole("group", { name: "来源权限与优先级" });
  screen.getByRole("switch", { name: "允许在线查找 Tag" });
  search("内容 Tag 上限");
  expect(screen.queryByRole("group", { name: "来源权限与优先级" })).toBeNull();
  expect(
    screen.getByRole<HTMLSelectElement>("combobox", { name: "内容 Tag 上限" })
      .disabled,
  ).toBe(true);
  search("");
  click("展开或收起允许在线查找 Tag子设置");
  const group = within(screen.getByRole("group", { name: "来源权限与优先级" }));
  expect(
    group.getAllByRole("switch").map((s) => s.getAttribute("aria-checked")),
  ).toEqual(["true", "true", "true", "true"]);
  expect(group.getByText(/仅本地查询/)).toBeTruthy();
  fireEvent.click(group.getByRole("switch", { name: "Hitomi" }));
  for (const [name, icon] of [
    ["上移 Hitomi", "arrowUp"],
    ["下移 E-Hentai", "arrowDown"],
  ]) {
    expect(
      screen.getByRole("button", { name }).querySelector("svg")?.dataset.icon,
    ).toBe(icon);
  }
  click("上移 Hitomi");
  click("下移 E-Hentai");
  change("请求超时（秒）", "61");
  screen.getByText(/请求超时须/);
  change("请求超时（秒）", "25");
  change("本地代理地址", "file:///invalid");
  screen.getByText(/代理地址须/);
  expect(
    group.getByRole<HTMLButtonElement>("button", { name: "保存来源设置" })
      .disabled,
  ).toBe(true);
  change("本地代理地址", "http://localhost:8123");
  click("保存来源设置");
  await screen.findByText(/保存失败，请检查来源设置/);
  failSave = false;
  click("保存来源设置");
  await screen.findByText("来源设置已保存");
  expect(invoke).toHaveBeenCalledWith("plugins_set_config", {
    args: {
      sources: [
        { id: "hitomi", enabled: false },
        { id: "eh", enabled: true },
        { id: "chaika", enabled: true },
        { id: "offline_eh", enabled: true },
      ],
      timeoutSecs: 25,
      proxyUrl: "http://localhost:8123",
    },
  });
  fireEvent.click(screen.getByRole("switch", { name: "允许在线查找 Tag" }));
  await waitFor(() =>
    expect(screen.queryByText("已关闭联网，不会向任何来源发请求")).toBeNull(),
  );
  search("已关闭联网");
  expect(screen.queryByRole("group", { name: "来源权限与优先级" })).toBeNull();
  expect(screen.getByRole("status").textContent).toBe(
    "没有找到「已关闭联网」相关的设置",
  );
});

test("关于与更新显示运行模式、默认自动检查并打开数据目录", async () => {
  const invoke = vi.fn(createLibraryMock(1));
  mockIPC(invoke, { shouldMockEvents: true });
  const info = await commands.appInfo();
  render(
    <SettingsPage
      info={{ ...info, installMode: "installed" }}
      onReset={() => {}}
    />,
  );
  await screen.findByText("安装版");
  expect(
    screen.getByText("v" + (trialVersion || __APP_VERSION__)),
  ).toBeTruthy();
  expect(
    screen
      .getByRole("switch", { name: "启动时自动检查更新" })
      .getAttribute("aria-checked"),
  ).toBe("true");
  fireEvent.click(screen.getByRole("button", { name: "打开目录" }));
  expect(invoke.mock.calls.some(([name]) => name === "app_open_data_dir")).toBe(
    true,
  );
});
