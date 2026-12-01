"use strict";

const invoke = window.__TAURI__.core.invoke;
const stage = document.querySelector("#stage");
const statusText = document.querySelector("#status");
const start = document.querySelector("#start");
const copy = document.querySelector("#copy");
const now = () => performance.now();
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
let config;
let phase = 0;

function url(id) {
  const key = config.offset + id;
  return config.arm.transport === "H"
    ? `http://127.0.0.1:${config.port}/p/${key}?t=${config.token}`
    : `http://benzi.localhost/p/${key}`;
}

async function load(img, id) {
  const begin = now();
  img.src = url(id);
  await img.decode();
  return { id, ms: now() - begin };
}

async function wall(ids, limit) {
  const begin = now();
  const images = ids.map(() => new Image());
  stage.replaceChildren(...images);
  const timings = [];
  let next = 0;
  async function worker() {
    while (next < ids.length) {
      const i = next++;
      timings.push(await load(images[i], ids[i]));
    }
  }
  await Promise.all(Array.from({ length: limit || ids.length }, worker));
  return { total_ms: now() - begin, timings };
}

async function pages(ids) {
  const timings = [];
  for (const id of ids) {
    const img = new Image();
    stage.replaceChildren(img);
    timings.push(await load(img, id));
  }
  return { timings };
}

async function preload(ids) {
  const pending = new Map();
  const timings = [];
  function queue(i) {
    const item = { img: new Image(), hit: false };
    // 提前安装拒绝处理器，解码失败在真正翻到该页时上报。
    item.ready = load(item.img, ids[i]).then(() => { item.hit = true; }, () => { item.error = true; });
    pending.set(i, item);
  }
  for (let i = 0; i < Math.min(4, ids.length); i++) queue(i);
  for (let i = 0; i < ids.length; i++) {
    const item = pending.get(i);
    const hit = item.hit;
    const begin = now();
    if (!hit) await item.ready;
    if (item.error) throw new Error("预加载解码失败");
    timings.push({ id: ids[i], ms: hit ? 0 : now() - begin, hit });
    stage.replaceChildren(item.img);
    pending.delete(i);
    if (i + 4 < ids.length) queue(i + 4);
  }
  return { timings };
}

async function cancel(ids) {
  const begin = now();
  for (const id of ids) {
    const img = new Image();
    img.src = url(id);
    stage.append(img);
  }
  await sleep(Math.max(0, 100 - (now() - begin)));
  stage.replaceChildren();
  const removed = now();
  await invoke("drain_reads");
  return { removed_epoch_ms: performance.timeOrigin + removed, removal_delay_ms: removed - begin };
}

function showReport(md) {
  const table = document.querySelector("#summary");
  for (const line of md.split("\n").filter(s => s.startsWith("|") && !s.startsWith("|---"))) {
    const row = table.insertRow();
    for (const field of line.slice(1, -1).split("|")) row.insertCell().textContent = field.trim();
  }
  statusText.textContent = "测试完成，已保存 JSON 和 Markdown。";
  copy.hidden = false;
  copy.onclick = async () => {
    try { await navigator.clipboard.writeText(md); copy.textContent = "已复制"; }
    catch {
      const text = document.createElement("textarea");
      text.value = md; document.body.append(text); text.select();
      copy.textContent = document.execCommand("copy") ? "已复制" : "请复制选中文本";
      if (copy.textContent === "已复制") text.remove();
    }
  };
}

async function run() {
  start.hidden = true;
  const { arm, options, covers, large } = config;
  phase = 1;
  stage.classList.toggle("page", ["S2", "S3", "S4"].includes(arm.scenario));
  let raw;
  switch (arm.scenario) {
    case "S1": raw = await wall(covers, arm.limit); break;
    case "S2": raw = await pages(config.pages); break;
    case "S3": raw = await preload(config.pages); break;
    case "S4":
      await invoke("start_memory");
      phase = 2;
      raw = await pages(large);
      break;
    case "S5": raw = await cancel(covers); break;
    case "S6": {
      const batch = covers.slice(0, options.cache_covers);
      const first = await wall(batch, 0);
      stage.replaceChildren();
      const second = await wall(batch, 0);
      raw = { first_ms: first.total_ms, total_ms: second.total_ms };
      break;
    }
  }
  phase = 3;
  const md = await invoke("complete_arm", { raw });
  if (md) {
    stage.replaceChildren();
    showReport(md);
    if (options.auto) await invoke("finish", { success: true });
  }
}

async function fail(error) {
  statusText.textContent = String(error);
  await invoke("failed", { phase });
}

(async () => {
  config = await invoke("settings");
  const { arm } = config;
  statusText.textContent = `第 ${arm.round} 轮 · ${arm.scenario} / ${arm.transport} · ${config.index + 1} / ${config.arms}`;
  if (config.options.auto || config.index > 0) await run();
  else { start.hidden = false; start.onclick = () => run().catch(fail); }
})().catch(fail);
