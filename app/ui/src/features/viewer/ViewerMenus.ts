import type { MenuAction, MenuItem } from "../../components/ContextMenu";
import { fitLabels } from "./ReaderViewport";
import { fits, type useReaderPages } from "./useReaderPages";
import type { useViewerWindow } from "./useViewerWindow";
import type { useReaderActions } from "./useReaderActions";
import type { useReaderAds } from "./useReaderAds";

export type ViewerTools = {
  pages: ReturnType<typeof useReaderPages>;
  actions: ReturnType<typeof useReaderActions>;
  view: ReturnType<typeof useViewerWindow>;
};

export function viewerMenus(
  { pages, actions, view }: ViewerTools,
  {
    showAds,
    setShowAds,
  }: Pick<ReturnType<typeof useReaderAds>, "showAds" | "setShowAds">,
  trash: MenuAction,
) {
  const {
    count,
    go,
    move,
    rtl,
    spread,
    selectSpread,
    spreadMode,
    toggleCover,
    setDirection,
    animation,
    toggleAnimation,
    fit,
    setFit,
    zoom,
    setZoom,
    changeZoom,
    setRotate,
  } = pages;
  const {
    toggle,
    fullscreen,
    fullscreenLabel,
    setWindowFullscreen,
    pinned,
    togglePin,
    close,
  } = view;
  const {
    runFile,
    selected,
    savingBookmark,
    bookmarks,
    toggleBookmark,
    savingRating,
    work,
    rating,
    rate,
    adLabel,
    toggleAd,
    canRemove,
    removeAds,
    canOpenDetail,
  } = actions;
  const pageFiles: MenuAction[] = [
    {
      label: "打开所在位置",
      run: () => runFile("reveal"),
    },
    { label: "复制图片", run: () => runFile("clipboard") },
    { label: "复制到…", run: () => runFile("copy") },
  ];
  type ViewOption = MenuAction & { checked: boolean };
  const layoutItems: ViewOption[] = [
    {
      label: "单页",
      checked: spread === "single",
      shortcut: "D",
      run: () => selectSpread(0),
    },
    {
      label: "双页",
      checked: spread === "double",
      shortcut: "D",
      run: () => selectSpread(1),
    },
    {
      label: "封面单独",
      checked: spreadMode === 2,
      disabled: spread === "single",
      run: toggleCover,
    },
    {
      label: "从左到右",
      checked: !rtl,
      run: () => setDirection("ltr"),
    },
    {
      label: "从右到左",
      checked: rtl,
      run: () => setDirection("rtl"),
    },
  ];
  const displayItems: ViewOption[] = [
    {
      label: "显示广告页",
      checked: showAds === "true",
      run: () => setShowAds(showAds === "true" ? "false" : "true"),
    },
    {
      label: "翻页动画",
      checked: animation === "true",
      run: toggleAnimation,
    },
  ];
  const fitItems = fits.map((mode) => ({
    label: fitLabels[mode],
    checked: fit === mode && !zoom,
    run: () => {
      setFit(mode);
      setZoom(undefined);
    },
  }));
  const favoriteLabel = selected ? "取消收藏" : "收藏这一页";
  const previousKey = rtl ? "→" : "←";
  const nextKey = rtl ? "←" : "→";
  const contextItems: MenuItem[] = [
    { label: "页面列表", shortcut: "G", run: () => toggle("contextList") },
    {
      label: favoriteLabel,
      shortcut: "B",
      disabled: savingBookmark || !bookmarks.value,
      run: () => void toggleBookmark(),
    },
    {
      label: "评分",
      disabled: savingRating || !work.value,
      children: [
        ...[2, 4, 6, 8, 10].map((score, index) => ({
          label: "★" + (index + 1),
          checked: rating === score,
          run: () => void rate(score),
        })),
        { label: "清除评分", icon: "eraser", run: () => void rate(null) },
      ],
    },
    { label: adLabel, shortcut: "A", run: () => void toggleAd() },
    {
      separator: true,
      label: "跳转",
      children: [
        { label: "上一页", shortcut: previousKey, run: () => move(-1) },
        { label: "下一页", shortcut: nextKey, run: () => move(1) },
        { label: "第一页", shortcut: "Home", run: () => go(0) },
        { label: "最后一页", shortcut: "End", run: () => go(count - 1) },
      ],
    },
    {
      label: "视图",
      children: [
        ...fitItems,
        ...layoutItems,
        {
          separator: true,
          label: "放大",
          shortcut: "Ctrl +",
          run: () => changeZoom(1),
          disabled: zoom === 400,
        },
        {
          label: "缩小",
          shortcut: "Ctrl -",
          run: () => changeZoom(-1),
          disabled: zoom === 25,
        },
        {
          label: "回到适应",
          shortcut: "Ctrl 0",
          run: () => setZoom(undefined),
        },
        {
          label: "旋转",
          shortcut: "R",
          run: () => setRotate((v) => (v + 90) % 360),
        },
        ...displayItems,
      ],
    },
    {
      label: "文件",
      children: [
        ...pageFiles,
        {
          label: "删除这个版本的广告页",
          disabled: !canRemove,
          run: removeAds,
        },
        { label: "图像信息", shortcut: "I", run: () => toggle("contextInfo") },
      ],
    },
    {
      label: "作品详情",
      disabled: !canOpenDetail,
      run: () => toggle("contextDetail"),
    },
    {
      separator: true,
      label: fullscreenLabel,
      shortcut: "F11",
      run: () => void setWindowFullscreen(!fullscreen),
    },
    { label: "固定控件", checked: pinned === "true", run: togglePin },
    { ...trash, separator: true },
    {
      separator: true,
      label: "关闭阅读器",
      shortcut: "Esc",
      run: () => void close(),
    },
  ];

  // 顶栏只渲染 label，禁用原因需一并显示，执行时也检查版本状态。
  const fileItems = [
    ...pageFiles,
    trash.disabledReason
      ? { ...trash, label: `${trash.label}（${trash.disabledReason}）` }
      : trash,
  ];
  return { contextItems, fileItems, favoriteLabel, previousKey, nextKey };
}
