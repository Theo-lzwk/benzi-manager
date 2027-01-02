import type { ButtonHTMLAttributes } from "react";
import {
  materialIconPaths,
  type MaterialIconName,
} from "../components/materialIcons";
const icons = {
  ...materialIconPaths,
  personFilled: "M12 12a5 5 0 1 0 0-10 5 5 0 1 0 0 10M2 22v-2c0-8 20-8 20 0v2z",
};
type IconName = MaterialIconName | "person" | "personFilled";
const paths = {
  我的: "person",
  搜索: "search",
  重命名系列: "edit",
  净化标题: "cleanTitle",
  归入系列: "series",
  删除系列: "trash",
  更换封面: "image",
  片假名注音: "meaning",
  完整标题: "fitWidth",
  展开: "chevron",
  更多: "moreVertical",
  刷新: "refresh",
  重置: "reset",
  阅读: "play",
  排序: "sort",
  书架: "library",
  星标: "star",
  文件夹: "folder",
  合集: "collections",
  历史: "history",
  详情: "article",
  收藏: "bookmark",
  设置: "settings",
  light: "light",
  dark: "dark",
  system: "system",
  返回: "previous",
  关闭: "close",
  画质: "quality",
  布局: "doublePage",
  阅读方向: "direction",
  目录: "gridMedium",
  标签: "tag",
  添加: "plus",
  待确认: "info",
  忽略: "eyeOff",
  屏蔽: "block",
  左: "previous",
  右: "next",
  清除: "eraser",
  保存: "save",
  清空: "trash",
  扫码: "qrScan",
  列表: "list",
  宫格: "gridMedium",
  多选: "multiSelect",
  筛选: "filterFunnel",
  勾选: "checkSharp",
  升序: "arrowUp",
  降序: "arrowDown",
  连接: "lan",
  离线: "offline",
  异常: "alert",
  列数: "gridMedium",
  评分: "heart",
  评分实心: "heartFilled",
  背景: "dark",
  背景浅: "light",
} as const satisfies Record<string, IconName>;
const filled: Partial<Record<keyof typeof paths, IconName>> = {
  我的: "personFilled",
  书架: "libraryFilled",
  合集: "collectionsFilled",
  收藏: "bookmarkFilled",
  评分: "heartFilled",
};
export function Glyph({
  icon,
  active = false,
}: {
  icon: keyof typeof paths;
  active?: boolean;
}) {
  const name = (active && filled[icon]) || paths[icon];
  return (
    <svg data-icon={name} viewBox="0 0 24 24" fill="currentColor" aria-hidden>
      {icon === "升序" || icon === "降序" ? (
        <g
          stroke="currentColor"
          strokeWidth="2"
          fill="none"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path opacity={icon === "升序" ? 1 : 0.28} d="M6 20V4m-4 5 4-5 4 5" />
          <path
            opacity={icon === "降序" ? 1 : 0.28}
            d="M18 4v16m-4-5 4 5 4-5"
          />
        </g>
      ) : active && icon === "历史" ? (
        <path
          fillRule="evenodd"
          d={materialIconPaths.history + " M13 5a7 7 0 1 0 0 14a7 7 0 1 0 0-14"}
        />
      ) : (
        <path
          fillRule={icon === "我的" ? "evenodd" : undefined}
          d={icons[name]}
        />
      )}
    </svg>
  );
}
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
      <Glyph
        icon={icon}
        active={!!props["aria-current"] || !!props["aria-pressed"]}
      />
    </button>
  );
}
