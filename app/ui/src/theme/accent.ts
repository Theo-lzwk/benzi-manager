import { useLayoutEffect } from "react";

export const accentLabels = {
  "#F2C94C": "暖阳黄",
  "#FFD54F": "明亮黄",
  "#FFCC00": "活力黄",
  "#50BBA7": "薄荷绿",
  "#FB7299": "樱花粉",
  "#607D8B": "雾霾灰",
  "#2196F3": "晴空蓝",
  "#FF9800": "活力橙",
  "#673AB7": "深邃紫",
};
export type Accent = keyof typeof accentLabels;
export const accents = Object.keys(accentLabels) as Accent[];

export function readAccent(value: unknown): Accent {
  return accents.find((accent) => accent === value) ?? accents[0];
}

export function accentPalette(accent: Accent, theme: "light" | "dark") {
  const light = theme === "light";
  // 雾霾灰配白字不足 4.5:1，改用黑字并在按下时略微提亮。
  const whiteText = accent === "#673AB7";
  const gray = accent === "#607D8B";
  const channels = [1, 3, 5].map((i) => parseInt(accent.slice(i, i + 2), 16));
  function mix(target: number, weight: number) {
    return (
      "#" +
      channels
        .map((v) =>
          Math.round(v + (target - v) * weight)
            .toString(16)
            .padStart(2, "0"),
        )
        .join("")
    );
  }
  const ink = light ? mix(0, 0.56) : mix(255, 0.53);
  const paper = light ? 255 : 30;
  return {
    "--accent": accent,
    "--on-accent": whiteText ? "#ffffff" : gray ? "#000000" : "#101010",
    "--accent-hover": whiteText ? mix(0, 0.1) : mix(255, 0.16),
    "--accent-active": whiteText
      ? mix(0, 0.18)
      : gray
        ? mix(255, 0.07)
        : mix(0, 0.06),
    "--selected-bg": mix(paper, 0.84),
    "--selected-bg-hover": mix(paper, 0.78),
    "--selected-bg-active": mix(paper, 0.72),
    "--selected-border": light ? mix(0, 0.38) : mix(255, 0.36),
    "--accent-icon": ink,
    "--accent-text": light ? mix(0, 0.76) : mix(255, 0.76),
    "--focus-ring": ink,
    "--accent-disabled": mix(paper, 0.5),
  };
}

export function useAccent(accent: Accent, theme: "light" | "dark") {
  useLayoutEffect(() => {
    const { style } = document.documentElement;
    const palette = accentPalette(accent, theme);
    for (const [key, value] of Object.entries(palette))
      style.setProperty(key, value);
    return () => {
      for (const key of Object.keys(palette)) style.removeProperty(key);
    };
  }, [accent, theme]);
}
