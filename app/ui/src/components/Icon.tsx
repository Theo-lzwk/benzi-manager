import type { SVGProps } from "react";

const paths = {
  library: "M3 4h7v7H3z M14 4h7v7h-7z M3 15h7v6H3z M14 15h7v6h-7z",
  list: "M9 5h12 M9 12h12 M9 19h12 M3 5h2 M3 12h2 M3 19h2",
  folder: "M3 7V5h6l3 3h9v12H3z",
  file: "M6 3h8l4 4v14H6z M14 3v5h4 M12 10v3m0 2v2",
  meaning: "M4 4h6v6H4z M14 14h6v6h-6z M7 10v7h7 M10 7h7v7",
  settings:
    "M10 3h4l.7 2.5 1.6.9 2.5-.7 2 3.5-1.8 1.8v2l1.8 1.8-2 3.5-2.5-.7-1.6.9L14 21h-4l-.7-2.5-1.6-.9-2.5.7-2-3.5L5 13v-2L3.2 9.2l2-3.5 2.5.7 1.6-.9z M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
  display: "M3 4h18v13H3z M8 21h8 M12 17v4 M7 8h3v5H7z M14 8h3v5h-3z",
  star: "m12 2 3 6.5 7 .9-5.1 5 1.2 7.1-6.1-3.4-6.1 3.4 1.2-7.1-5.1-5 7-.9z",
  search: "M15 15l5 5 M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0z",
  offline:
    "M3 3l18 18 M8 8l-3 3a4 4 0 0 0 6 6l2-2 M11 7l2-2a4 4 0 0 1 6 6l-3 3",
  alert: "M12 3l10 17H2z M12 9v4 M12 16v1",
  close: "M5 5l14 14 M19 5L5 19",
  plus: "M12 5v14 M5 12h14",
  arrow: "M5 12h14 M13 6l6 6-6 6",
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
      <path d={paths[name]} />
    </svg>
  );
}
