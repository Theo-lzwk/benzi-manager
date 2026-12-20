import type { SVGProps } from "react";

const paths = {
  lan: "M8 3h8v6H8z M12 9v4 M5 16v-3h14v3 M2 16h6v5H2z M16 16h6v5h-6z",
  broom:
    "M14 10l7-7 M12 8l4 4-2 2-4-4z M10 10c-2 3-5 4-8 4 2 5 7 7 13 7l-1-7 M7 19l2-3 M11 20l1-3",
  info: "M12 11v6 M12 7h.01",
  phone:
    "M7 2h10a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2 M11 18h2",
  home: "M3 10l9-7 9 7v11h-7v-7h-4v7H3z",
  star: "M12 2l3.1 6.4 7.1 1-5.1 5 1.2 7L12 18l-6.3 3.4 1.2-7-5.1-5 7.1-1z",
  heart: "M12 21 3 12C-2 5 7-1 12 6 17-1 26 5 21 12Z",
  minimize: "M4 12h16",
  maximize: "M4 4h16v16H4z",
  restore: "M4 8h12v12H4z M8 8V4h12v12h-4",
  library: "M3 4h7v7H3z M14 4h7v7h-7z M3 15h7v6H3z M14 15h7v6h-7z",
  list: "M9 5h12 M9 12h12 M9 19h12 M3 5h2 M3 12h2 M3 19h2",
  folder: "M3 7V5h6l3 3h9v12H3z",
  tag: "M3 4h8l10 10-7 7L3 10z M7.5 7.5h.01",
  chevron: "M6 9l6 6 6-6",
  file: "M6 3h8l4 4v14H6z M14 3v5h4 M12 10v3m0 2v2",
  meaning: "M4 4h6v6H4z M14 14h6v6h-6z M7 10v7h7 M10 7h7v7",
  history: "M3 12a9 9 0 1 1 2.6 6.4 M3 5v7h7 M12 7v5l4 2",
  duplicates: "M8 8h12v13H8z M16 5V3H4v13h1",
  stats: "M3 3v18h18 M8 17v-5 M13 17V7 M18 17v-8",
  settings:
    "M10 3h4l.7 2.5 1.6.9 2.5-.7 2 3.5-1.8 1.8v2l1.8 1.8-2 3.5-2.5-.7-1.6.9L14 21h-4l-.7-2.5-1.6-.9-2.5.7-2-3.5L5 13v-2L3.2 9.2l2-3.5 2.5.7 1.6-.9z M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
  filter: "M3 4h18l-7 8v6l-4 2v-8z",
  display:
    "M3 7h4m4 0h10M3 17h10m4 0h4M7 7a2 2 0 1 0 4 0a2 2 0 1 0-4 0M13 17a2 2 0 1 0 4 0a2 2 0 1 0-4 0",
  search: "M15 15l5 5 M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0z",
  offline:
    "M3 3l18 18 M8 8l-3 3a4 4 0 0 0 6 6l2-2 M11 7l2-2a4 4 0 0 1 6 6l-3 3",
  alert: "M12 3l10 17H2z M12 9v4 M12 16v1",
  moreVertical:
    "M11.4 5a.6.6 0 1 0 1.2 0 .6.6 0 1 0-1.2 0 M11.4 12a.6.6 0 1 0 1.2 0 .6.6 0 1 0-1.2 0 M11.4 19a.6.6 0 1 0 1.2 0 .6.6 0 1 0-1.2 0",
  refresh:
    "M20 9a8.5 8.5 0 0 0-15-2L3 10m0-6v6h6 M4 15a8.5 8.5 0 0 0 15 2l2-3m0 6v-6h-6",
  trash: "M3 6h18 M9 6V3h6v3 M5 6l1 15h12l1-15 M10 10v7 M14 10v7",
  arrowUp: "M12 20V4 M5 11l7-7 7 7",
  arrowDown: "M12 4v16 M5 13l7 7 7-7",
  gridSmall: "M3 3h18v18H3z M9 3v18 M15 3v18 M3 9h18 M3 15h18",
  gridMedium: "M3 3h18v18H3z M12 3v18 M3 12h18",
  gridLarge: "M3 3h18v18H3z",
  close: "M5 5l14 14 M19 5L5 19",
  minus: "M5 12h14",
  rotate: "M20 10A8 8 0 1 0 20 15 M20 4v6h-6",
  previous: "M15 5l-7 7 7 7",
  next: "M9 5l7 7-7 7",
  plus: "M12 5v14 M5 12h14",
  arrow: "M5 12h14 M13 6l6 6-6 6",
  arrowLeft: "M19 12H5 M11 6l-6 6 6 6",
  fitWindow: "M3 4h18v16H3z M8 8h8v8H8z",
  fitWidth: "M3 4v16 M21 4v16 M5 12h14 M8 9l-3 3 3 3 M16 9l3 3-3 3",
  fitOriginal: "M3 7V3h4 M17 3h4v4 M21 17v4h-4 M7 21H3v-4 M8 8h8v8H8z",
  blockedImage: "M3 3l18 18 M3 7v13h13 M8 4h13v12 M4 17l5-5 M14 10l2-2 4 4",
  singlePage: "M6 3h12v18H6z",
  doublePage: "M2 4h9v16H2z M13 4h9v16h-9z",
  coverAlone: "M3 4h8v16H3z M14 6h7 M14 12h7 M14 18h7",
  pageAnimation: "M9 4h12v16H9z M6 7H3 M6 12H1 M6 17H3",
  fullscreen: "M3 9V3h6 M15 3h6v6 M21 15v6h-6 M9 21H3v-6",
  exitFullscreen: "M3 9h6V3 M15 3v6h6 M21 15h-6v6 M9 21v-6H3",
  pin: "M8 3h8l-1 7 3 3v2H6v-2l3-3z M12 15v6",
  light:
    "M12 2v3 M12 19v3 M2 12h3 M19 12h3 M5 5l2 2 M17 17l2 2 M5 19l2-2 M17 7l2-2 M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0z",
  dark: "M20 15A9 9 0 0 1 9 4a9 9 0 1 0 11 11z",
} as const;

export function Icon({
  name,
  ...props
}: SVGProps<SVGSVGElement> & { name: keyof typeof paths }) {
  return (
    <svg
      aria-hidden="true"
      data-icon={name}
      width="18"
      height="18"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
      strokeLinejoin="round"
      {...props}
    >
      {name === "info" && <circle cx="12" cy="12" r="9.5" />}
      <path d={paths[name]} />
    </svg>
  );
}
