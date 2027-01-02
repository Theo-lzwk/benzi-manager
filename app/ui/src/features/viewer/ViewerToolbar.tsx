import { useRef } from "react";
import { LibraryMenu } from "../libraries/LibraryMenu";
import { Kbd } from "../../components/Kbd";
import { Rating } from "../../components/Rating";
import { WindowButtons } from "./ReaderWindow";
import { GlossTitle } from "../../components/GlossTitle";
import { Icon } from "../../components/Icon";
import { ReaderProgress } from "./ReaderProgress";
import { fitLabels } from "./ReaderViewport";
import { ImageInfo } from "./PageActions";
import { Hint, Menu } from "./Menus";

import type { ViewerTools, viewerMenus } from "./ViewerMenus";
type ToolbarProps = ViewerTools & { menus: ReturnType<typeof viewerMenus> };

export function ViewerHeader({
  view,
  pages,
  actions,
  menus,
  title,
  stage,
  openFavorites,
}: ToolbarProps & {
  title: string;
  stage: React.RefObject<HTMLDivElement | null>;
  openFavorites?: () => void;
}) {
  const {
    frameless,
    controls,
    panel,
    toggle,
    dismiss,
    close,
    pinned,
    pinLabel,
    togglePin,
    fullscreen,
    fullscreenLabel,
    setWindowFullscreen,
  } = view;
  const { count, page, label, goOriginal } = pages;
  const {
    selected,
    adLabel,
    toggleAd,
    result,
    bookmarks,
    savingBookmark,
    toggleBookmark,
    canOpenDetail,
  } = actions;
  const { fileItems } = menus;
  const name = result?.info?.name.split(/[\\/]/u).pop() ?? "…";
  return (
    <header
      data-tauri-drag-region={frameless ? "" : undefined}
      className="viewer-toolbar viewer-glass"
      onDoubleClick={(event) => {
        if (
          fullscreen &&
          event.target instanceof Element &&
          !event.target.closest(
            "button, input, select, textarea, [role='menu'], .viewer-popover",
          )
        )
          void setWindowFullscreen(false);
      }}
      {...controls.control(
        "top",
        panel === "file" ||
          panel === "info" ||
          panel === "bookmarks" ||
          panel === "detail" ||
          panel === "tags",
      )}
    >
      <LibraryMenu compact />
      <h2
        data-tauri-drag-region={frameless ? "" : undefined}
        title={count ? `${title} › ${name} [${label(page)}]` : title}
      >
        <span>
          <GlossTitle text={title} />
        </span>
        {selected && (
          <Icon
            name="bookmarkFilled"
            className="favorite-star"
            role="img"
            aria-hidden={false}
            aria-label="已收藏"
            style={{ flexShrink: 0 }}
          />
        )}
        {!!count && (
          <>
            {" "}
            › <span>{name}</span>
            <b>[{label(page)}]</b>
          </>
        )}
      </h2>
      {!!count && (
        <>
          <div className="viewer-anchor">
            <button
              type="button"
              aria-haspopup="menu"
              aria-expanded={panel === "file"}
              onClick={() => toggle("file")}
            >
              文件
            </button>
            {panel === "file" && (
              <Menu>
                {fileItems.map((item) => (
                  <button
                    key={item.label}
                    type="button"
                    role="menuitem"
                    disabled={Boolean(item.disabledReason)}
                    title={item.disabledReason}
                    onClick={() => {
                      if (item.disabledReason) return;
                      dismiss();
                      item.run();
                    }}
                  >
                    {item.label}
                  </button>
                ))}
                <button
                  type="button"
                  role="menuitem"
                  aria-label={adLabel}
                  onClick={() => void toggleAd()}
                >
                  {adLabel}
                  <Kbd keys="A" />
                </button>
              </Menu>
            )}
          </div>
          <div className="viewer-anchor">
            <button
              type="button"
              aria-expanded={panel === "info"}
              onClick={() => toggle("info")}
            >
              信息
              <Hint text="图像信息" keys="I" />
            </button>
            {panel === "info" && <ImageInfo result={result} stage={stage} />}
          </div>
          <div className="viewer-anchor">
            <button
              type="button"
              aria-haspopup="menu"
              aria-expanded={panel === "bookmarks"}
              onClick={() => toggle("bookmarks")}
            >
              收藏
            </button>
            {panel === "bookmarks" && (
              <Menu>
                <button
                  type="button"
                  role="menuitem"
                  aria-keyshortcuts="B"
                  disabled={savingBookmark || !bookmarks.value}
                  onClick={() => void toggleBookmark()}
                >
                  {selected ? "取消收藏" : "收藏这一页"} <Kbd keys="B" />
                </button>
                <hr />
                <div role="group" aria-label="本作品的收藏">
                  <small>本作品的收藏</small>
                  {bookmarks.error && (
                    <button
                      type="button"
                      role="menuitem"
                      onClick={bookmarks.reload}
                    >
                      重试
                    </button>
                  )}
                  {bookmarks.value?.map((item) => (
                    <button
                      type="button"
                      role="menuitem"
                      key={item.id}
                      onClick={() => {
                        dismiss();
                        goOriginal(item.page);
                      }}
                    >
                      第 {item.page + 1} 页
                    </button>
                  ))}
                </div>
                <hr />
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => void close(openFavorites)}
                >
                  打开收藏页
                </button>
              </Menu>
            )}
          </div>
        </>
      )}
      {count > 0 && (
        <>
          <button
            type="button"
            disabled={!canOpenDetail}
            aria-label="作品标签"
            aria-haspopup="dialog"
            aria-expanded={panel === "tags"}
            onClick={() => toggle("tags")}
          >
            标签
          </button>
          <button
            type="button"
            disabled={!canOpenDetail}
            aria-haspopup="dialog"
            aria-expanded={panel === "detail"}
            onClick={() => toggle("detail")}
          >
            详情
          </button>
        </>
      )}
      {frameless && <WindowButtons />}
      <button
        type="button"
        aria-label={pinLabel}
        aria-pressed={pinned === "true"}
        onClick={togglePin}
      >
        <Icon name="pin" />
        <Hint text={pinLabel} />
      </button>
      <button
        type="button"
        aria-label={fullscreenLabel}
        onClick={() => void setWindowFullscreen(!fullscreen)}
      >
        <Icon name={fullscreen ? "exitFullscreen" : "fullscreen"} />
        <Hint text={fullscreenLabel} keys="F11" />
      </button>
      <button type="button" aria-label="关闭" onClick={() => void close()}>
        <Icon name="close" />
        <Hint text="关闭" keys="Esc" />
      </button>
    </header>
  );
}

export function ViewerFooter({ view, pages, actions, menus }: ToolbarProps) {
  const { controls, panel, toggle, focusStage } = view;
  const {
    page,
    count,
    rtl,
    go,
    move,
    label,
    zoom,
    changeZoom,
    fit,
    nextFit,
    cycleFit,
    setRotate,
    spreadLabels,
    spreadMode,
    nextSpread,
    toggleSpread,
    setDirection,
  } = pages;
  const {
    runFile,
    selected,
    savingBookmark,
    bookmarks,
    toggleBookmark,
    rating,
    work,
    savingRating,
    rate,
  } = actions;
  const { favoriteLabel, previousKey, nextKey } = menus;
  const focusRating = useRef(false);
  const fitText = zoom ? zoom + "%" : fitLabels[fit];
  return (
    <footer
      className="viewer-progress viewer-glass"
      {...controls.control(
        "bottom",
        panel === "list" ||
          panel === "rating" ||
          panel === "detail" ||
          panel === "tags",
      )}
    >
      <button
        type="button"
        aria-label="打开所在位置"
        onClick={() => runFile("reveal")}
      >
        <Icon name="folder" />
        <Hint text="打开所在位置" />
      </button>
      <button
        type="button"
        aria-label="页面列表"
        aria-expanded={panel === "list"}
        onClick={() => toggle("list")}
      >
        <Icon name="list" />
        <Hint text="页面列表" keys="G" />
      </button>
      <div className="viewer-group">
        <button
          type="button"
          aria-label="缩小"

          disabled={zoom === 25}
          onClick={() => changeZoom(-1)}
        >
          <Icon name="minus" />
          <Hint text="缩小" keys="Ctrl -" />
        </button>
        <button
          type="button"
          className="viewer-fit-button"
          aria-label={"切换适应方式，当前" + fitText}
          onClick={cycleFit}
        >
          <Icon name="search" />
          {fitText}
          <Hint
            text={"当前：" + fitText + "，点击切换为 " + fitLabels[nextFit]}
            keys="F"
          />
        </button>
        <button
          type="button"
          aria-label="放大"

          disabled={zoom === 400}
          onClick={() => changeZoom(1)}
        >
          <Icon name="plus" />
          <Hint text="放大" keys="Ctrl =" />
        </button>
      </div>
      <button
        type="button"
        aria-label="旋转"
        onClick={() => setRotate((v) => (v + 90) % 360)}
      >
        <Icon name="rotate" />
        <Hint text="旋转" keys="R" />
      </button>

      <div className="viewer-group">
        <button
          type="button"
          aria-label={"单双页，当前" + spreadLabels[spreadMode]}
          onClick={toggleSpread}
        >
          <Icon
            name={
              spreadMode === 0
                ? "singlePage"
                : spreadMode === 1
                  ? "doublePage"
                  : "coverAlone"
            }
          />
          <Hint
            text={
              "当前：" +
              spreadLabels[spreadMode] +
              "，点击切换为 " +
              spreadLabels[nextSpread]
            }
            keys="D"
          />
        </button>
        <button
          type="button"
          aria-label={"阅读方向，当前" + (rtl ? "从右到左" : "从左到右")}
          onClick={() => setDirection(rtl ? "ltr" : "rtl")}
        >
          <Icon name={rtl ? "arrowLeft" : "arrow"} />
          <Hint
            text={
              rtl
                ? "当前：从右到左，点击切换为 从左到右"
                : "当前：从左到右，点击切换为 从右到左"
            }
          />
        </button>
        <button
          type="button"
          className="viewer-favorite"
          aria-label={favoriteLabel}
          aria-pressed={!!selected}
          disabled={savingBookmark || !bookmarks.value}
          onClick={() => void toggleBookmark()}
        >
          <Icon name={selected ? "bookmarkFilled" : "bookmark"} />
          <Hint text={favoriteLabel} keys="B" />
        </button>
        <div className="viewer-anchor">
          <button
            type="button"
            className="viewer-rating-trigger"
            aria-label="评分"
            aria-expanded={panel === "rating"}
            onClick={(event) => {
              focusRating.current = event.detail === 0;
              toggle("rating");
            }}
          >
            <Icon name={rating !== null ? "heartFilled" : "heart"} />
            {rating}
            <Hint text="评分" />
          </button>
          {panel === "rating" && (
            <div
              className="viewer-rating viewer-glass"
              title={
                work.value?.ratingSource === "folder" ? "来自文件夹" : undefined
              }
              ref={(node) => {
                if (!node || !focusRating.current) return;
                focusRating.current = false;
                node.querySelector("button")?.focus();
              }}
            >
              {work.error ? (
                <button type="button" onClick={work.reload}>
                  重试加载评分
                </button>
              ) : (
                <Rating
                  value={rating}
                  disabled={savingRating || !work.value}
                  reserveReset
                  onChange={(value) => void rate(value)}
                />
              )}
            </div>
          )}
        </div>
      </div>
      <div className="viewer-group">
        <button type="button" aria-label="上一页" onClick={() => move(-1)}>
          <Icon name={rtl ? "next" : "previous"} />
          <Hint text="上一页" keys={previousKey} />
        </button>
        <button type="button" aria-label="下一页" onClick={() => move(1)}>
          <Icon name={rtl ? "previous" : "next"} />
          <Hint text="下一页" keys={nextKey} />
        </button>
      </div>
      <ReaderProgress
        label={label}
        onDragStart={() => controls.setDragging(true)}
        onDragEnd={() => {
          controls.setDragging(false);
          focusStage();
        }}
        page={page}
        count={count}
        rtl={rtl}
        go={go}
      />
    </footer>
  );
}
