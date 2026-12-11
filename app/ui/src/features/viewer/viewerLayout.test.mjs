import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";

test("阅读区避开固定的 32px 进度带，进度条隐藏时仍保留该行", () => {
  const { document, getComputedStyle } = globalThis;
  const stylesheet = document.createElement("style");
  const source = resolve(
    dirname(fileURLToPath(import.meta.url)),
    "../../App.css",
  );
  stylesheet.textContent = readFileSync(source, "utf8");
  const viewer = document.createElement("div");
  viewer.className = "viewer";
  viewer.innerHTML = `
    <div class="viewer-layout" data-pinned="false">
      <header class="viewer-toolbar"></header>
      <div class="viewer-body"></div>
      <footer class="viewer-progress" data-hidden="false"></footer>
    </div>`;
  document.head.append(stylesheet);
  document.body.append(viewer);
  try {
    const layout = viewer.querySelector(".viewer-layout");
    const body = viewer.querySelector(".viewer-body");
    const progress = viewer.querySelector(".viewer-progress");
    for (const hidden of [false, true]) {
      progress.dataset.hidden = String(hidden);
      expect(getComputedStyle(layout).gridTemplateRows).toBe(
        "auto minmax(0, 1fr) 32px",
      );
      expect(getComputedStyle(body).gridRow).toBe("2");
      expect(getComputedStyle(progress).gridRow).toBe("3");
      expect(getComputedStyle(progress).position).toBe("relative");
      expect(getComputedStyle(progress).display).toBe("flex");
    }
    expect(getComputedStyle(progress).opacity).toBe("0");
  } finally {
    viewer.remove();
    stylesheet.remove();
  }
});
