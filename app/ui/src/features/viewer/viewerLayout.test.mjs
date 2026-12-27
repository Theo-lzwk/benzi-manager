import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { expect, test } from "vitest";
import { loadCss } from "../../styles/loadCss.mjs";

const here = dirname(fileURLToPath(import.meta.url));

function normalizeRgb(value) {
  const hex = value.trim().match(/^#([0-9a-f]{6})$/i);
  if (!hex) return value.trim().toLowerCase();
  const n = Number.parseInt(hex[1], 16);
  return `rgb(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255})`;
}

test("浮动控件不占空间，固定后阅读区域避开上下控件", () => {
  const { document, getComputedStyle } = globalThis;
  const stylesheet = document.createElement("style");
  const source = resolve(here, "./viewer.css");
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

test("浅色与深色模式下桌面书签常驻橙色且双端阅读器评分红心同色并居中", () => {
  const { document, getComputedStyle } = globalThis;
  const desktopCss =
    loadCss(pathToFileURL(resolve(here, "../../theme/tokens.css"))) +
    loadCss(pathToFileURL(resolve(here, "../../App.css"))) +
    readFileSync(resolve(here, "./viewer.css"), "utf8");
  const mobileCss = loadCss(
    pathToFileURL(resolve(here, "../../mobile/mobile.css")),
  );
  const stylesheet = document.createElement("style");
  stylesheet.textContent = desktopCss + "\n" + mobileCss;
  const host = document.createElement("div");
  host.innerHTML = `
    <div class="viewer">
      <div class="viewer-layout">
        <header class="viewer-toolbar">
          <svg class="favorite-star"></svg>
          <button type="button" class="viewer-pin-sample" aria-pressed="true"><svg></svg></button>
        </header>
        <footer class="viewer-progress">
          <button type="button" class="viewer-favorite" aria-pressed="false"><svg></svg></button>
          <button type="button" class="viewer-rating-trigger"><svg></svg></button>
          <div class="viewer-rating">
            <div class="rating">
              <div class="hearts"><button type="button"><svg class="heart"></svg></button></div>
              <output>5 / 10</output>
              <button type="button" class="icon-action rating-reset"></button>
            </div>
          </div>
        </footer>
      </div>
    </div>
    <div class="mobile" data-theme="dark">
      <div class="reader">
        <div class="readerQuickBar">
          <button type="button" class="icon readerFavBtn"></button>
          <button type="button" class="icon readerRateBtn"></button>
        </div>
        <div class="options quickRatingPopover">
          <div class="dragRating">
            <div class="rating">
              <div class="hearts"><button type="button"><svg class="heart"></svg></button></div>
              <output>9 / 10</output>
            </div>
          </div>
          <button type="button" class="icon"></button>
        </div>
      </div>
    </div>`;
  document.head.append(stylesheet);
  document.body.append(host);
  try {
    const layout = host.querySelector(".viewer-layout");
    const headerFav = host.querySelector(".favorite-star");
    const pinSvg = host.querySelector(".viewer-pin-sample svg");
    const fav = host.querySelector(".viewer-favorite");
    const favSvg = host.querySelector(".viewer-favorite svg");
    const rateSvg = host.querySelector(".viewer-rating-trigger svg");
    const ratingBox = host.querySelector(".viewer-rating .rating");
    const mobileRoot = host.querySelector(".mobile");
    const mobileFav = host.querySelector(".readerFavBtn");
    const mobileRate = host.querySelector(".readerRateBtn");
    const mobilePopover = host.querySelector(".quickRatingPopover");

    for (const theme of ["light", "dark"]) {
      document.documentElement.dataset.theme = theme;
      mobileRoot.dataset.theme = theme;

      expect(
        getComputedStyle(document.documentElement)
          .getPropertyValue("--bookmark-color")
          .trim()
          .toLowerCase(),
      ).toBe("#ff9800");
      expect(
        getComputedStyle(document.documentElement)
          .getPropertyValue("--rating-color")
          .trim()
          .toLowerCase(),
      ).toBe("#ef4444");

      const bookmarkColor = normalizeRgb(getComputedStyle(mobileFav).color);
      expect(bookmarkColor).toBe("rgb(255, 152, 0)");

      // 桌面书签按钮及其子 SVG：未选中、已选中、禁用状态均常驻橙色，不被全局 aria-pressed svg 覆盖
      fav.setAttribute("aria-pressed", "false");
      fav.disabled = false;
      expect(normalizeRgb(getComputedStyle(fav).color)).toBe(bookmarkColor);
      expect(normalizeRgb(getComputedStyle(favSvg).color)).toBe(bookmarkColor);
      expect(normalizeRgb(getComputedStyle(headerFav).color)).toBe(
        bookmarkColor,
      );

      fav.setAttribute("aria-pressed", "true");
      expect(normalizeRgb(getComputedStyle(fav).color)).toBe(bookmarkColor);
      expect(normalizeRgb(getComputedStyle(favSvg).color)).toBe(bookmarkColor);
      expect(getComputedStyle(fav).backgroundColor).toMatch(
        /^(transparent|rgba\(0,\s*0,\s*0,\s*0\))$/,
      );

      fav.disabled = true;
      expect(normalizeRgb(getComputedStyle(fav).color)).toBe(bookmarkColor);
      expect(normalizeRgb(getComputedStyle(favSvg).color)).toBe(bookmarkColor);

      fav.setAttribute("aria-pressed", "false");
      expect(normalizeRgb(getComputedStyle(fav).color)).toBe(bookmarkColor);
      expect(normalizeRgb(getComputedStyle(favSvg).color)).toBe(bookmarkColor);

      // 非收藏按钮的全局选中 SVG 颜色保持 var(--accent-icon) 不变
      const accentIcon = normalizeRgb(
        getComputedStyle(document.documentElement).getPropertyValue(
          "--accent-icon",
        ),
      );
      expect(normalizeRgb(getComputedStyle(pinSvg).color)).toBe(accentIcon);
      expect(accentIcon).toBe(
        theme === "light" ? "rgb(112, 90, 0)" : "rgb(255, 231, 135)",
      );

      // 悬停与按下态也显式覆盖子 SVG 为 var(--bookmark-color)
      expect(desktopCss).toContain(
        ".viewer .viewer-progress button.viewer-favorite:hover:enabled svg",
      );
      expect(desktopCss).toContain(
        ".viewer .viewer-progress button.viewer-favorite:active:enabled svg",
      );

      // 双端阅读器评分颜色完全一致（#ef4444）
      const desktopHeart = getComputedStyle(layout)
        .getPropertyValue("--heart")
        .trim()
        .toLowerCase();
      const mobileHeart = getComputedStyle(mobilePopover)
        .getPropertyValue("--heart")
        .trim()
        .toLowerCase();
      expect(desktopHeart).toBe("#ef4444");
      expect(mobileHeart).toBe("#ef4444");
      expect(getComputedStyle(rateSvg).color).toBe(
        getComputedStyle(mobileRate).color,
      );

      // 5 个 32px 的心形按钮占中列，两侧各保留一个重置按钮的宽度。
      const desktopScore = getComputedStyle(ratingBox.querySelector("output"));
      expect(desktopScore.gridArea).toBe("1 / 2");
      expect(desktopScore.textAlign).toBe("center");
      // 手机分数独占整行，重置按钮只与红心同行。
      expect(getComputedStyle(mobilePopover).display).toBe("grid");
      for (const wrapper of [".dragRating", ".rating"]) {
        expect(
          getComputedStyle(mobilePopover.querySelector(wrapper)).display,
        ).toBe("contents");
      }
      const mobileScore = getComputedStyle(
        mobilePopover.querySelector("output"),
      );
      expect(mobileScore.gridColumn).toBe("1 / -1");
      expect(mobileScore.textAlign).toBe("center");
      expect(
        getComputedStyle(mobilePopover.querySelector(".icon")).gridArea,
      ).toBe("2 / 3");
      expect(
        getComputedStyle(mobilePopover.querySelector(".hearts")).gridArea,
      ).toBe("2 / 2");
      expect(getComputedStyle(mobilePopover).gridTemplateColumns).toBe(
        "44px minmax(0, 1fr) 44px",
      );
      expect(getComputedStyle(ratingBox).gridTemplateColumns).toBe(
        "32px 160px 32px",
      );
      expect(
        getComputedStyle(ratingBox.querySelector(".hearts")).gridArea,
      ).toBe("2 / 2");
      const reset = ratingBox.querySelector(".rating-reset");
      expect(getComputedStyle(reset).gridArea).toBe("2 / 3");
      const heartButton = ratingBox.querySelector(".hearts button");
      const style = getComputedStyle(heartButton);
      expect(style.backgroundColor).toMatch(/transparent|rgba\(0, 0, 0, 0\)/);
      expect(style.boxShadow).toBe("none");
      expect(style.width).toBe("32px");
      expect(desktopCss).toContain(
        ".viewer .viewer-rating .hearts button:is(:hover, :active):enabled",
      );

      // 浮框内评分行无额外顶部偏移，视觉居中
      expect(getComputedStyle(ratingBox).marginTop).toBe("0px");
    }
  } finally {
    delete document.documentElement.dataset.theme;
    host.remove();
    stylesheet.remove();
  }
});
