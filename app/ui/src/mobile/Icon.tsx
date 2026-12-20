import type { ButtonHTMLAttributes } from "react";
const paths = {
  书架: "M3 4h4v16H3zM10 4v16M14 5l4-1 4 15-4 1z",
  合集: "M3 7h18v14H3zM6 3h12M9 12h6",
  历史: "M3 12a9 9 0 1 0 3-7L3 8m0-5v5h5m4-1v6l3 2",
  收藏: "M12 21 3 12C-2 4 7 0 12 7c5-7 14-3 9 5Z",
  设置: "M10 2h4l.8 2.7 2 .9 2.6-.9 2 3.5-2 2v3.6l2 2-2 3.5-2.6-.9-2 .9L14 22h-4l-.8-2.7-2-.9-2.6.9-2-3.5 2-2v-3.6l-2-2 2-3.5 2.6.9 2-.9ZM15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0",
  light:
    "M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5",
  dark: "M20.8 14A9 9 0 1 1 10 3.2 8 8 0 0 0 20.8 14Z",
  system: "M2 4h20v13H2zM12 17v3m-4 0h8M12 7v7a3.5 3.5 0 0 0 0-7",
  返回: "M20 12H4m7-7-7 7 7 7",
  关闭: "M6 6l12 12M6 18 18 6",
  画质: "M2 5h20v14H2zM6 9v6m4-6v6m-4-3h4m4-3v6h1a3 3 0 0 0 0-6z",
  布局: "M2 4h20v16H2zM12 4v16",
  阅读方向: "M3 8h18l-4-4M21 16H3l4 4",
  封面: "M5 6a3 3 0 0 1 3-3h11v18H8a3 3 0 0 1-3-3ZM5 18q0-3 3-3h11M10 7h5",
  目录: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  左: "M15 5l-7 7 7 7",
  右: "M9 5l7 7-7 7",
  清除: "M20 3l-8 9M9 9l6 5-4 7q-6 0-9-6ZM6 12l7 6M16 21h6",
  广告: "M2 12Q12 -2 22 12Q12 26 2 12ZM4 21 20 3",
};
export function IconButton({
  icon,
  label = icon,
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  icon: keyof typeof paths;
  label?: string;
}) {
  return (
    <button
      type="button"
      className="icon"
      aria-label={label}
      title={label}
      {...props}
    >
      <svg viewBox="0 0 24 24" aria-hidden>
        <path d={paths[icon]} />
      </svg>
    </button>
  );
}
