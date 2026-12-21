import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";
import { test, expect } from "vitest";

test("完整标题卡片撑满行高，底栏自动贴底且非裁切封面透明居中", () => {
  const { document, getComputedStyle } = globalThis;
  const sheet = document.createElement("style");
  sheet.textContent = readFileSync(
    resolve(dirname(fileURLToPath(import.meta.url)), "library.css"),
    "utf8",
  );
  const tile = document.createElement("div");
  tile.className = "cover-tile";
  tile.innerHTML =
    '<div class="tile-content"><div class="cover-image cover-fit-contain"><img class="cover-picture"></div><div class="tile-label"><span class="tile-title"></span><span class="tile-meta"></span></div></div>';
  document.head.append(sheet);
  document.body.append(tile);
  try {
    const style = (selector) => getComputedStyle(tile.querySelector(selector));
    expect(style(".tile-content").flexGrow).toBe("1");
    expect(style(".tile-label").flexGrow).toBe("1");
    expect(style(".tile-meta").marginTop).toBe("auto");
    expect(style(".cover-fit-contain").backgroundColor).toBe("transparent");
    expect(style(".cover-picture").objectPosition).toBe("center");
  } finally {
    sheet.remove();
    tile.remove();
  }
});
