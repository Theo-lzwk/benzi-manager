import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { AdPreferences, HiddenAds } from "./Ads";
import type { AdSettings } from "../../ipc";

afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
  localStorage.clear();
});

test("展开详情广告列表，按原始页码否决", async () => {
  const invoke = vi.fn((name: string) =>
    name === "ads_reasons"
      ? [
          { page: 2, reason: "qr" },
          { page: 4, reason: "filename" },
        ]
      : [4],
  );
  mockIPC(invoke);
  const changed = vi.fn();
  render(<HiddenAds editionId={3} rev="ab" onChange={changed} />);
  fireEvent.click(await screen.findByText("已隐藏 2 页广告"));
  expect(screen.getByText("二维码")).toBeTruthy();
  expect(screen.getByAltText("第 3 页").getAttribute("src")).toContain(
    "/page/3/2?v=ab",
  );
  await act(async () => fireEvent.click(screen.getAllByText("不是广告")[0]));
  expect(invoke).toHaveBeenCalledWith("ads_unmark", {
    args: { editionId: 3, page: 2 },
  });
  expect(changed).toHaveBeenCalledWith(3, [4]);
  expect(screen.getByText("已隐藏 1 页广告")).toBeTruthy();
});

test("广告设置管理指纹、检查队列、原样传递 JSON", async () => {
  const settings: AdSettings = {
    enabled: true,
    qr: true,
    signatures: [
      {
        id: 7,
        group: "示例组",
        sampleEditionId: 5,
        samplePage: 2,
        createdAt: 1000,
        hits: 3,
      },
    ],
  };
  const json =
    '{"version":1,"signatures":[{"hash":9223372036854775807,"group":null}]}';
  let finishRefresh!: (value: AdSettings) => void;
  const refresh = new Promise<AdSettings>((resolve) => {
    finishRefresh = resolve;
  });
  let delayRefresh = false;
  const invoke = vi.fn((name: string) => {
    if (name === "ads_settings")
      return delayRefresh ? refresh : { ...settings };
    if (name === "ads_enable") settings.enabled = false;
    if (name === "ads_delete") settings.signatures = [];
    if (name === "ads_export") return json;
    return null;
  });
  mockIPC(invoke);
  const click = vi
    .spyOn(HTMLAnchorElement.prototype, "click")
    .mockImplementation(() => {});
  const blob = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:test");
  render(<AdPreferences />);
  const toggle = await screen.findByRole("switch", { name: "自动识别广告页" });
  expect(toggle.getAttribute("aria-checked")).toBe("true");
  await act(async () => fireEvent.click(toggle));
  expect(invoke).toHaveBeenCalledWith("ads_enable", {
    args: { enabled: false, qr: true },
  });
  expect(toggle.getAttribute("aria-checked")).toBe("false");
  const qr = screen.getByRole("switch", { name: "用二维码识别广告页" });
  expect(qr.getAttribute("aria-checked")).toBe("true");
  await act(async () => fireEvent.click(qr));
  expect(invoke).toHaveBeenCalledWith("ads_enable", {
    args: { enabled: false, qr: false },
  });
  expect(screen.queryByText("示例组")).toBeNull();
  expect(screen.queryByAltText("样例页")).toBeNull();
  const run = async (name: string) =>
    act(async () => fireEvent.click(screen.getByRole("button", { name })));
  await run("检查全部作品");
  await run("取消检查");
  expect(invoke.mock.calls.map((c) => c[0])).toContain("ads_scan");
  expect(invoke.mock.calls.map((c) => c[0])).toContain("ads_cancel");
  await run("导出指纹库");
  expect(click).toHaveBeenCalled();
  expect(await (blob.mock.calls[0][0] as Blob).text()).toBe(json);
  const more = screen.getByRole("button", { name: "显示更多" });
  const slot = more.closest(".settings-field-trailing");
  expect(slot).toBeTruthy();
  const controls = slot?.previousElementSibling;
  expect(controls?.classList.contains("settings-field-control")).toBe(true);
  expect(controls?.querySelector("button:last-of-type")).toBe(
    screen.getByRole("button", { name: "导入指纹库" }),
  );
  expect(more.title).toBe("显示更多");
  expect(more.querySelector("svg")?.dataset.icon).toBe("next");
  await run("显示更多");
  const dialog = screen.getByRole("dialog", { name: "广告页指纹库" });
  expect(dialog.contains(screen.getByText("示例组"))).toBe(true);
  expect(dialog.contains(screen.getByText(/命中 3 次/))).toBe(true);
  expect(dialog.contains(screen.getByAltText("样例页"))).toBe(true);
  expect(screen.getByRole("button", { name: "删除" }).title).toBe("删除");
  expect(
    screen.getByRole("button", { name: "删除" }).querySelector("svg")?.dataset
      .icon,
  ).toBe("trash");
  expect(screen.getByRole("button", { name: "关闭" }).title).toBe("关闭");
  expect(
    screen.getByRole("button", { name: "关闭" }).querySelector("svg")?.dataset
      .icon,
  ).toBe("close");
  delayRefresh = true;
  await run("删除");
  expect(screen.getByText("指纹库（0）")).toBeTruthy();
  expect(screen.getByText("暂无指纹")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "删除" })).toBeNull();
  delayRefresh = false;
  await act(async () => finishRefresh(settings));
  await run("关闭");
  expect(dialog.isConnected).toBe(false);
  expect(invoke).toHaveBeenCalledWith("ads_delete", { args: { id: 7 } });
  expect(screen.queryByText("示例组")).toBeNull();
  await act(async () =>
    fireEvent.change(screen.getByLabelText("指纹库 JSON"), {
      target: { files: [new File([json], "test.json")] },
    }),
  );
  expect(invoke).toHaveBeenCalledWith("ads_import", { args: { json } });
});
