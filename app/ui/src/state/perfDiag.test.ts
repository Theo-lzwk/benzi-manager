import { afterEach, test, expect, vi } from "vitest";
import { writeUiPref } from "./uiPrefs";
import {
  buildPerfSummary,
  countPerf,
  recordPerf,
  resetPerfStats,
  perfStart,
  elapsedPerf,
} from "./perfDiag";
const summary = () => JSON.parse(buildPerfSummary());
const empty = { count: 0, p50: null, p95: null, max: null };
afterEach(() => {
  writeUiPref("diag.perfEnabled", "false");
  resetPerfStats();
  vi.restoreAllMocks();
});
test("默认关闭，打点不读时钟也不采样", () => {
  const clock = vi.spyOn(performance, "now");
  countPerf("cacheHits");
  recordPerf("queueMs", 1);
  elapsedPerf("fetchMs", perfStart());
  expect(clock).not.toHaveBeenCalled();
  expect(summary().queueMs).toEqual(empty);
  expect(summary().counts.cacheHits).toBe(0);
});
test("每项仅保留最近 500 条，暂停保留数据，重置丢弃在途样本", () => {
  const clock = vi.spyOn(performance, "now").mockReturnValue(10);
  writeUiPref("diag.perfEnabled", "true");
  const start = perfStart();
  recordPerf("decodeMs", 9999);
  for (let i = 1; i <= 500; i++) recordPerf("decodeMs", i + 0.16);
  countPerf("cancels");
  clock.mockReturnValue(30);
  writeUiPref("diag.perfEnabled", "false");
  clock.mockReturnValue(60);
  expect(summary().uptimeMs).toBe(20);
  expect(summary().decodeMs).toEqual({
    count: 500,
    p50: 250.2,
    p95: 475.2,
    max: 500.2,
  });
  writeUiPref("diag.perfEnabled", "true");
  resetPerfStats();
  elapsedPerf("displayMs", start);
  expect(summary().displayMs).toEqual(empty);
  expect(summary().decodeMs).toEqual(empty);
  expect(summary().counts.cancels).toBe(0);
});
test("时钟读数相同也丢弃重置或停用前开始的计时", () => {
  const clock = vi.spyOn(performance, "now").mockReturnValue(10);
  writeUiPref("diag.perfEnabled", "true");
  const beforeReset = perfStart();
  resetPerfStats();
  const beforePause = perfStart();
  writeUiPref("diag.perfEnabled", "false");
  writeUiPref("diag.perfEnabled", "true");
  const current = perfStart();
  clock.mockReturnValue(20);
  elapsedPerf("queueMs", beforeReset);
  elapsedPerf("fetchMs", beforePause);
  elapsedPerf("displayMs", current);
  expect(summary().queueMs).toEqual(empty);
  expect(summary().fetchMs).toEqual(empty);
  expect(summary().displayMs).toEqual({ count: 1, p50: 10, p95: 10, max: 10 });
});
test("摘要严格限定字段，不读标题、路径、文件名、网址和令牌", () => {
  const secret =
    "合成标题 C:\\mock\\sample.jpg https://example.invalid/?token=private";
  const title = document.title;
  document.title = secret;
  localStorage.setItem("mock", secret);
  try {
    writeUiPref("diag.perfEnabled", "true");
    countPerf("cacheMisses");
    recordPerf("fetchMs", 5);
    expect(summary()).toEqual({
      schemaVersion: 1,
      appVersion: __APP_VERSION__,
      viewport: {
        width: innerWidth,
        height: innerHeight,
        dpr: devicePixelRatio,
      },
      uptimeMs: expect.any(Number),
      counts: { cacheHits: 0, cacheMisses: 1, cancels: 0 },
      queueMs: empty,
      fetchMs: { count: 1, p50: 5, p95: 5, max: 5 },
      decodeMs: empty,
      displayMs: empty,
      scrollFrameMs: empty,
    });
    expect(buildPerfSummary()).not.toMatch(
      /合成标题|mock|sample|https|token|private/,
    );
  } finally {
    document.title = title;
    localStorage.removeItem("mock");
  }
});
