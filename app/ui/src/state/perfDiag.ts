import { readUiPref, subscribe } from "./uiPrefs";

type Metric =
  "queueMs" | "fetchMs" | "decodeMs" | "displayMs" | "scrollFrameMs";
type Ring = { values: number[]; next: number };
const capacity = 500;
let samples: Partial<Record<Metric, Ring>> = {};
let counts = { cacheHits: 0, cacheMisses: 0, cancels: 0 };
let uptime = 0;
let since =
  readUiPref("diag.perfEnabled") === "true" ? performance.now() : undefined;

// 与偏好同步，避免图片热路径反复访问 localStorage。暂停期间保留统计供复制。
subscribe(() => {
  const enabled = readUiPref("diag.perfEnabled") === "true";
  if (enabled && since === undefined) since = performance.now();
  if (!enabled && since !== undefined) {
    uptime += performance.now() - since;
    since = undefined;
  }
});

export function isPerfDiagEnabled() {
  return since !== undefined;
}
export function perfStart() {
  return isPerfDiagEnabled() ? performance.now() : undefined;
}
export function countPerf(key: keyof typeof counts) {
  if (isPerfDiagEnabled()) counts[key]++;
}
export function elapsedPerf(metric: Metric, start: number | undefined) {
  if (since === undefined || start === undefined || start < since) return;
  recordPerf(metric, performance.now() - start);
}
export function recordPerf(metric: Metric, ms: number) {
  if (!isPerfDiagEnabled() || !Number.isFinite(ms) || ms < 0) return;
  const ring: Ring = (samples[metric] ??= { values: [], next: 0 });
  ring.values[ring.next] = ms;
  ring.next = (ring.next + 1) % capacity;
}
export function resetPerfStats() {
  samples = {};
  counts = { cacheHits: 0, cacheMisses: 0, cancels: 0 };
  uptime = 0;
  since = perfStart();
}
function round(ms: number) {
  return Math.round(ms * 10) / 10;
}
function stats(metric: Metric) {
  const sorted = samples[metric]?.values.slice().sort((a, b) => a - b);
  const count = sorted?.length ?? 0;
  const percentile = (p: number) =>
    sorted ? round(sorted[Math.ceil(count * p) - 1]) : null;
  return {
    count,
    p50: percentile(0.5),
    p95: percentile(0.95),
    max: percentile(1),
  };
}
// 仅序列化固定字段，不接收或保存请求上下文。
export function buildPerfSummary() {
  return JSON.stringify({
    schemaVersion: 1,
    appVersion: __APP_VERSION__,
    viewport: {
      width: window.innerWidth,
      height: window.innerHeight,
      dpr: window.devicePixelRatio,
    },
    uptimeMs: round(
      uptime + (since === undefined ? 0 : performance.now() - since),
    ),
    counts: {
      cacheHits: counts.cacheHits,
      cacheMisses: counts.cacheMisses,
      cancels: counts.cancels,
    },
    queueMs: stats("queueMs"),
    fetchMs: stats("fetchMs"),
    decodeMs: stats("decodeMs"),
    displayMs: stats("displayMs"),
    scrollFrameMs: stats("scrollFrameMs"),
  });
}
