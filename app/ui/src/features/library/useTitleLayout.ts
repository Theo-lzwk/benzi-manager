import { useUiPref } from "../../state/uiPrefs";

// 封面墙和最近看过共用行距与行数，虚拟列表还需计入首行注音的留白。
export function useTitleLayout() {
  const [fullTitles] = useUiPref("display.fullTitles");
  const [gloss] = useUiPref("display.katakanaGloss");
  const full = fullTitles === "true";
  const lineHeight = gloss === "true" ? 22 : 16;
  const glossTop = gloss === "true" ? 4 : 0;
  return {
    full,
    lineHeight,
    glossTop,
    titleProps: {
      "data-full-titles": full,
      style: { "--title-line": lineHeight + "px" } as React.CSSProperties,
    },
  };
}
