// 仅验证真实前端的调度和结果结构，不用模拟解码器产生基准数据。
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const js = fs.readFileSync(path.join(__dirname, "../web/bench.js"), "utf8");

for (const transport of ["H", "P"]) {
  for (const [scenario, limit] of [["S1", 0], ["S1", 6], ["S2", 1], ["S3", 3], ["S4", 1], ["S5", 0], ["S6", 0]]) {
    test(`${transport} ${scenario} (${limit})`, { timeout: 5000 }, async () => {
      const urls = [], commands = [];
      let active = 0, peak = 0, lastWall;
      class Image {
        set src(url) { urls.push(url); }
        async decode() {
          peak = Math.max(peak, ++active);
          await new Promise(resolve => setImmediate(resolve));
          active--;
        }
      }
      const stage = {
        classList: { toggle() {} },
        replaceChildren(...imgs) { lastWall = imgs; },
        append(img) { lastWall = [img]; },
      };
      const cfg = {
        options: { auto: true, cache_covers: 5 }, index: 0, arms: 14,
        arm: { round: 1, scenario, transport, limit }, port: 8000, token: "synthetic",
        offset: 12, covers: Array.from({ length: 9 }, (_, i) => i),
        pages: [0, 1, 2, 3, 4, 5, 6, 7], large: [8, 9],
      };
      const result = await new Promise((resolve, reject) => {
        async function invoke(command, payload) {
          commands.push(command);
          if (command === "settings") return cfg;
          if (command === "complete_arm") { resolve(payload.raw); return null; }
          if (command === "failed") reject(new Error("场景失败"));
        }
        vm.runInNewContext(js, { window: { __TAURI__: { core: { invoke } } }, document: {
          querySelector: selector => selector === "#stage" ? stage : {},
        }, Image, performance, setTimeout });
      });
      const ids = urls.map(s => {
        const u = new URL(s);
        assert.equal(u.origin, transport === "H" ? "http://127.0.0.1:8000" : "http://benzi.localhost");
        assert.equal(u.search, transport === "H" ? "?t=synthetic" : "");
        assert.match(u.pathname, /^\/p\/\d+$/);
        return Number(u.pathname.slice(3)) - cfg.offset;
      });
      if (scenario === "S1") {
        assert.deepEqual(ids, cfg.covers);
        assert.equal(peak, limit || cfg.covers.length);
        assert.equal(result.timings.length, cfg.covers.length);
        assert.ok(result.total_ms >= 0);
      } else if (scenario === "S2" || scenario === "S3") {
        assert.deepEqual(ids, cfg.pages);
        assert.equal(peak, scenario === "S2" ? 1 : 4);
        assert.deepEqual(Array.from(result.timings, t => t.id), cfg.pages);
        if (scenario === "S3") assert.ok(result.timings.every(t => typeof t.hit === "boolean"));
      } else if (scenario === "S4") {
        assert.deepEqual(ids, cfg.large);
        assert.deepEqual(commands, ["settings", "start_memory", "complete_arm"]);
      } else if (scenario === "S5") {
        assert.deepEqual(ids, cfg.covers);
        assert.equal(lastWall.length, 0);
        assert.ok(commands.includes("drain_reads"));
        assert.ok(result.removed_epoch_ms > 0);
      } else {
        const batch = cfg.covers.slice(0, cfg.options.cache_covers);
        assert.deepEqual(ids, [...batch, ...batch]);
        assert.ok(result.total_ms >= 0 && result.first_ms >= 0);
      }
    });
  }
}
