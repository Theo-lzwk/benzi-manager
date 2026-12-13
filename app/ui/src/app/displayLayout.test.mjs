import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";

// Vitest 默认移除 CSS 导入，加载实际主题和应用样式。
const source = dirname(fileURLToPath(import.meta.url));
const css = (path) => readFileSync(resolve(source, path), "utf8");
const styles = css("../theme/tokens.css") + css("../App.css");

test("深浅主题的单选、复选与开关共用强调色，开启时圆钮为白色", () => {
  const { document, getComputedStyle } = globalThis;
  const sheet = document.createElement("style");
  sheet.textContent = styles;
  const group = document.createElement("div");
  group.innerHTML =
    '<input type="radio" checked><input type="checkbox" checked><button class="settings-switch" aria-checked="true"><span class="settings-switch-track"></span></button>';
  document.head.append(sheet);
  document.body.append(group);
  try {
    for (const theme of ["dark", "light"]) {
      document.documentElement.dataset.theme = theme;
      const accent = getComputedStyle(
        document.documentElement,
      ).getPropertyValue("--accent");
      expect(accent).toBeTruthy();
      for (const input of group.querySelectorAll("input")) {
        expect(getComputedStyle(input).getPropertyValue("accent-color")).toBe(
          accent,
        );
      }
      expect(
        getComputedStyle(group.querySelector("span")).backgroundColor,
      ).toBe(accent);
    }
    expect(styles).toMatch(
      /\.settings-switch\[aria-checked="true"\] \.settings-switch-track::before \{[^}]*background: #fff/,
    );
    expect(styles).toMatch(
      /\.settings-switch-track::before \{[^}]*background: var\(--text-dim\)/,
    );
  } finally {
    delete document.documentElement.dataset.theme;
    group.remove();
    sheet.remove();
  }
});

test("完整标题的封面墙和列表分别限制为六行和三行", () => {
  expect(styles).not.toMatch(
    /min-height:\s*calc\(6\s*\*\s*var\(--title-line\)/,
  );
  // happy-dom 不返回厂商前缀属性，直接核对限定完整标题模式的规则。
  expect(styles).toMatch(/\.tile-title \{[^}]*-webkit-line-clamp: 2/);
  expect(styles).toMatch(
    /\[data-full-titles="true"\] \.tile-title \{[^}]*-webkit-line-clamp: 6/,
  );
  expect(styles).toMatch(
    /\[data-full-titles="true"\] \.row-title \{[^}]*-webkit-line-clamp: 3/,
  );
});

test("主页的进度样式不覆盖卡片标题，注音标题共用资料库行距", () => {
  expect(styles).not.toMatch(/\.recent-grid\s+p\s*\{/);
  expect(styles).toMatch(/\.recent-grid \.recent-progress\s*\{/);
  expect(styles).toContain(
    ":is(.library-page, .home-page) .tile-title:has(.title-gloss)",
  );
});
