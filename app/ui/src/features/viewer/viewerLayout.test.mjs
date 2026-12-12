import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";

test("浮动控件不占空间，固定后阅读区域避开上下控件", () => {
  const { document, getComputedStyle } = globalThis;
  const stylesheet = document.createElement("style");
  const source = resolve(
    dirname(fileURLToPath(import.meta.url)),
    "./viewer.css",
  );
  stylesheet.textContent = readFileSync(source, "utf8");
  const viewer = document.createElement("div");
  viewer.className = "viewer";
  viewer.innerHTML = `
    <div class="viewer-layout" data-pinned="false">
      <header class="viewer-toolbar"></header>
      <div class="viewer-body"></div>
      <footer class="viewer-progress viewer-glass" data-edge="bottom" data-hidden="false"></footer>
    </div>`;
  document.head.append(stylesheet);
  document.body.append(viewer);
  try {
    const layout = viewer.querySelector(".viewer-layout");
    const body = viewer.querySelector(".viewer-body");
    const progress = viewer.querySelector(".viewer-progress");
    for (const hidden of [false, true]) {
      progress.dataset.hidden = String(hidden);
      expect(getComputedStyle(body).position).toBe("absolute");
      expect(getComputedStyle(progress).position).toBe("absolute");
      expect(getComputedStyle(progress).display).toBe("flex");
    }
    expect(getComputedStyle(progress).opacity).toBe("0");
    layout.dataset.pinned = "true";
    expect(getComputedStyle(body).inset).toContain("40px");
  } finally {
    viewer.remove();
    stylesheet.remove();
  }
});
