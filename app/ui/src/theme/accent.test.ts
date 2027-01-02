import { expect, test } from "vitest";
import { accents, accentPalette, readAccent } from "./accent";

function luminance(hex: string) {
  return [1, 3, 5].reduce((sum, i, index) => {
    const v = parseInt(hex.slice(i, i + 2), 16) / 255;
    const linear = v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
    return sum + linear * [0.2126, 0.7152, 0.0722][index];
  }, 0);
}

function contrast(a: string, b: string) {
  const x = luminance(a),
    y = luminance(b);
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

test("主题色旧数据和非法值回退活力黄", () => {
  for (const value of [
    undefined,
    null,
    "#F2C94C",
    "#FFD54F",
    "#ffe100",
    ["#2196F3"],
  ])
    expect(readAccent(value)).toBe("#FFCC00");
});

test.each(accents)("%s 浅深色按钮、选中项和焦点对比度", (accent) => {
  for (const theme of ["light", "dark"] as const) {
    const p = accentPalette(accent, theme);
    expect(p["--accent"]).toBe(accent);
    for (const bg of [accent, p["--accent-hover"], p["--accent-active"]])
      expect(contrast(bg, p["--on-accent"])).toBeGreaterThanOrEqual(4.5);
    for (const bg of [
      ...(theme === "light" ? ["#e9e9e6", "#f5f5f2"] : ["#1c1d1f", "#26282b"]),
      p["--selected-bg"],
      p["--selected-bg-hover"],
      p["--selected-bg-active"],
    ]) {
      expect(contrast(bg, p["--accent-text"])).toBeGreaterThanOrEqual(4.5);
      expect(contrast(bg, p["--accent-icon"])).toBeGreaterThanOrEqual(4.5);
      expect(contrast(bg, p["--focus-ring"])).toBeGreaterThanOrEqual(3);
    }
  }
});

test.each(accents)(
  "%s 桌面表头、链接、单选标记和焦点覆盖当前面板与悬停底色",
  (accent) => {
    for (const theme of ["light", "dark"] as const) {
      const p = accentPalette(accent, theme);
      // 普通面板、表层、悬停、设置行和选项叠加悬停、Tag 计数悬停。
      const backgrounds =
        theme === "light"
          ? ["#ffffff", "#f7f9fc", "#f1f1f2", "#e3e5e8", "#edf1f6"]
          : ["#30343c", "#393e48", "#454b56", "#494e57", "#3f434b"];
      for (const bg of backgrounds) {
        expect(contrast(bg, p["--accent-text"])).toBeGreaterThanOrEqual(4.5);
        expect(contrast(bg, p["--accent-icon"])).toBeGreaterThanOrEqual(3);
        expect(contrast(bg, p["--focus-ring"])).toBeGreaterThanOrEqual(3);
      }
    }
  },
);
