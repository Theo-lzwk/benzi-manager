import {
  type ComponentProps,
  type KeyboardEvent,
  type Ref,
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
} from "react";
import { ContextMenu, type MenuAnchor } from "../../components/ContextMenu";
import type { EditionId, WorkId } from "../../ipc";
import { PageImage } from "./PageImage";
import { ReaderViewport } from "./ReaderViewport";
import { ImageInfo } from "./PageActions";
import { useReaderAds } from "./useReaderAds";
import { useReaderPages } from "./useReaderPages";
import { useReaderActions } from "./useReaderActions";
import { useViewerWindow } from "./useViewerWindow";
import { viewerMenus } from "./ViewerMenus";
import { useEditionTrash } from "../library/WorkMenu";
import { ViewerHeader, ViewerFooter } from "./ViewerToolbar";
import { DetailDrawer } from "../detail/DetailDrawer";
import { hasEditingMenu } from "../../components/editable";
import { Modal } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import { PageList } from "./PageList";
import {
  departing,
  useReaderDeparture,
  departureFailure,
} from "../../state/departure";
import "./viewer.css";
export type ViewerHandle = {
  saveProgress: () => Promise<boolean> | undefined;
};

export function Viewer({
  editionId,
  title = "查看器",
  previousSave,
  startPage,
  favoritesRevision,
  openFavorites,
  drawer,
  onClose,
  ref,
}: {
  editionId: EditionId;
  title?: string;
  previousSave?: Promise<void>;
  startPage?: number;
  favoritesRevision?: number;
  drawer?: Omit<
    ComponentProps<typeof DetailDrawer>,
    "workId" | "close" | "openViewer" | "tagsOnly" | "readingVisible"
  > & { onChanged: (id: WorkId) => void };
  openFavorites?: () => void;
  onClose: (save?: Promise<void>) => void;
  ref?: Ref<ViewerHandle>;
}) {
  const stage = useRef<HTMLDivElement>(null);
  const [anchor, setAnchor] = useState<MenuAnchor>();

  const session = useReaderAds(editionId, {
    previousSave,
    startPage,
    refreshRevision: drawer?.refresh,
    favoritesRevision,
  });
  const {
    edition,
    error,
    retryRefresh,
    flushProgress,
    setShowAds,
    ads,
    removal,
  } = session;
  const pages = useReaderPages(session, stage);
  const {
    count,
    actual,
    requestedScreen,
    displayedScreen,
    turnStart,
    pictures,
    firstPage,
    transitioning,
    blocked,
    goOriginal,
    go,
    move,
    slideClass,
    rtl,
    toggleSpread,
    zoom,
    setZoom,
    changeZoom,
    rotate,
    setRotate,
    fit,
    cycleFit,
  } = pages;
  const view = useViewerWindow(stage, flushProgress, onClose, rtl, move);
  const {
    panel,
    setPanel,
    jump,
    setJump,
    controls,
    contextOpen,
    dismiss,
    toggle,
    escape,
    focusStage,
    closing,
    close,
    fullscreen,
    setWindowFullscreen,
    detailHost,
    drawerOpen,
    pinned,
  } = view;
  const actions = useReaderActions(
    editionId,
    session,
    pages,
    stage,
    dismiss,
    drawer,
  );
  const { workId, result, toggleAd, toggleBookmark } = actions;
  const tools = { view, pages, actions };
  const trash = useEditionTrash(() => {
    // 已移走的版本不再写入阅读进度。
    if (fullscreen) void setWindowFullscreen(false).finally(() => onClose());
    else onClose();
  });
  const current = actions.work.value?.editions.find(
    (item) => item.id === editionId,
  );
  const menus = viewerMenus(tools, session, {
    label: "移到回收站",
    disabledReason:
      !edition || !current
        ? "版本不可用"
        : current.status === "offline"
          ? "资料库离线"
          : current.status === "missing"
            ? "文件已失效"
            : current.status !== "ok"
              ? "版本无法读取"
              : undefined,
    run: () => {
      if (edition && current?.status === "ok")
        trash.request(editionId, actions.work.value?.card.title ?? title);
    },
  });
  useEffect(() => {
    stage.current?.focus({ preventScroll: true });
  }, []);

  useImperativeHandle(ref, () => ({
    saveProgress: flushProgress,
  }));
  useReaderDeparture(async () => {
    const pending = flushProgress();
    if (pending && !(await pending))
      throw departureFailure("阅读进度未保存，请留在当前资料库重试");
    if (fullscreen && !(await setWindowFullscreen(false)))
      throw departureFailure("未能退出全屏，请稍后重试");
  }, onClose);

  function keyDown(event: KeyboardEvent) {
    if (event.defaultPrevented || panel === "context") return;
    const target = event.target;
    if (
      departing() ||
      (target instanceof Element && target.closest(".catalog-menu"))
    )
      return;
    if (drawerOpen) return;
    if (event.key === "Escape" && panel) {
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) dismiss();
      return;
    }
    if (event.key === "Tab") {
      controls.wake();
      if (!panel && target === stage.current && !event.shiftKey) {
        const trigger = stage.current
          ?.closest(".viewer-layout")
          ?.querySelector<HTMLButtonElement>("[data-library-trigger]");
        if (trigger) {
          event.preventDefault();
          trigger.focus();
          return;
        }
      }
    }
    if (
      event.ctrlKey &&
      !event.altKey &&
      !event.metaKey &&
      ["=", "+", "-", "0"].includes(event.key) &&
      !(target instanceof HTMLInputElement && target.type !== "range")
    ) {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "0") setZoom(undefined);
      else changeZoom(event.key === "-" ? -1 : 1);
      return;
    }
    const slider =
      target instanceof HTMLInputElement && target.type === "range";
    if (
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      (target instanceof Element &&
        target.closest("input, textarea, select") &&
        !(slider && ["Escape", "F11"].includes(event.key))) ||
      hasEditingMenu(target) ||
      (event.key === " " && target instanceof HTMLButtonElement)
    )
      return;

    const key = event.key.toLowerCase();
    if (
      (zoom || fit === "original") &&
      event.shiftKey &&
      (key === "arrowleft" || key === "arrowright")
    ) {
      stage.current?.scrollBy({ left: key === "arrowleft" ? -80 : 80 });
      event.preventDefault();
      return;
    }

    switch (key) {
      case "escape":
        if (!event.repeat) escape();
        break;
      case "f11":
        if (!event.repeat && !closing.current)
          void setWindowFullscreen(!fullscreen);
        break;
      case "a":
        if (!event.repeat) void toggleAd();
        break;
      case "b":
        if (!event.repeat) void toggleBookmark();
        break;
      case "g":
        if (count && !event.repeat) toggle("list");
        break;
      case "i":
        if (count && !event.repeat) toggle("info");
        break;
      case "r":
        if (!event.repeat) setRotate((v) => (v + 90) % 360);
        break;
      case "f":
        if (!event.repeat) cycleFit();
        break;
      case "d":
        if (!event.repeat) toggleSpread();
        break;
      case "arrowleft":
        move(rtl ? 1 : -1);
        break;
      case "arrowright":
        move(rtl ? -1 : 1);
        break;
      case "pageup":
        move(-1);
        break;
      case "pagedown":
      case " ":
        move(1);
        break;
      case "home":
        go(0);
        break;
      case "end":
        go(count - 1);
        break;
      default:
        if (count && /^\d$/u.test(event.key)) {
          setPanel("list");
          setJump(event.key);
        } else return;
    }
    event.preventDefault();
    event.stopPropagation();
  }

  return (
    <>
      <Modal
        title="查看器"
        className="viewer"
        onClose={() => {
          if (
            !departing() &&
            !document.querySelector(
              '.viewer [data-library-trigger][aria-expanded="true"]',
            ) &&
            !hasEditingMenu(document.activeElement) &&
            !(document.activeElement instanceof HTMLInputElement)
          )
            escape();
        }}
      >
        <div
          className="viewer-layout"
          data-pinned={pinned}
          data-panel={panel}
          data-hidden={controls.cursorHidden && !panel}
          onContextMenu={(event) => {
            if (
              !count ||
              !(event.target instanceof Element) ||
              !event.target.closest(".viewer-body")
            )
              return;
            event.preventDefault();
            setAnchor({
              x: event.clientX,
              y: event.clientY,
              trigger: stage.current,
            });
            setPanel("context");
          }}
          onKeyDown={keyDown}
          onMouseMove={contextOpen ? undefined : controls.move}
          onMouseLeave={contextOpen ? undefined : controls.leave}
          onMouseDown={(e) => {
            if (
              e.target instanceof Element &&
              e.target.closest("button") &&
              !e.target.closest(".catalog-menu")
            )
              e.preventDefault();
          }}
          onClickCapture={(e) => {
            if (
              panel !== "context" &&
              e.target instanceof Element &&
              !e.target.closest(".catalog-menu") &&
              e.target.closest("button") &&
              e.detail > 0
            )
              focusStage();
          }}
        >
          {panel && <div className="viewer-dismiss" onClick={dismiss} />}
          <ViewerHeader
            {...tools}
            menus={menus}
            title={title}
            stage={stage}
            openFavorites={openFavorites}
          />
          {panel === "context" && anchor && (
            <ContextMenu
              label="阅读器菜单"
              anchor={anchor}
              items={menus.contextItems}
              onClose={dismiss}
            />
          )}
          {panel === "contextInfo" && (
            <ImageInfo result={result} stage={stage} />
          )}
          <ReaderViewport
            zoom={zoom}
            rotate={rotate}
            onZoom={changeZoom}
            stage={stage}
            fit={fit}
            first={firstPage}
            rtl={rtl}
            ready={!!count && !drawerOpen}
            onToggleFullscreen={
              !panel
                ? () => {
                    if (!closing.current)
                      void view.setWindowFullscreen(!view.fullscreen);
                  }
                : undefined
            }
            move={move}
          >
            {error ? (
              <p role="alert">
                {retryRefresh && "刷新版本失败，"}
                {error.message}
                {retryRefresh && <button onClick={retryRefresh}>重试</button>}
              </p>
            ) : !edition ? (
              <p role="status">正在打开版本…</p>
            ) : count === 0 ? (
              edition.pageCount ? (
                <p role="status">
                  已隐藏全部广告页{" "}
                  <button onClick={() => setShowAds("true")}>显示广告页</button>
                </p>
              ) : (
                <p role="status">这个版本没有可显示的页面</p>
              )
            ) : (
              <div
                className={`viewer-frame${displayedScreen.pending ? "" : slideClass}`}
                data-rotation={rotate}
              >
                <div className="viewer-spread">
                  {requestedScreen.length > 0 &&
                    (pictures?.length
                      ? pictures
                      : requestedScreen.map((page) => ({
                          page,
                          image: undefined,
                        }))
                    ).map(({ page, image }) => (
                      <PageImage
                        turnStart={turnStart}
                        key={page}
                        image={image}
                        ad={ads.has(page)}
                        pending={displayedScreen.pending}
                      />
                    ))}
                </div>
              </div>
            )}
          </ReaderViewport>
          <div className="viewer-overlay">
            {displayedScreen.error ? (
              <div className="viewer-page-error">
                <p role="alert">这一页无法显示：{displayedScreen.error}</p>
                <button
                  type="button"
                  onClick={() => {
                    focusStage();
                    displayedScreen.retry();
                  }}
                >
                  重试
                </button>
              </div>
            ) : (
              displayedScreen.pending &&
              (transitioning || blocked || displayedScreen.slow) && (
                <p role="status" className="viewer-loading">
                  {transitioning
                    ? "正在加载第 " +
                      requestedScreen.map((i) => i + 1).join("–") +
                      " 页… 当前显示第 " +
                      pictures?.map((p) => p.page + 1).join("–") +
                      " 页"
                    : "正在加载页面…"}
                </p>
              )
            )}
          </div>
          {!!count && edition && (
            <>
              {(["left", "right"] as const).map((side) => {
                const next = (side === "left") === rtl;
                const text = next ? "下一页" : "上一页";
                return (
                  <button
                    type="button"
                    key={side}
                    {...controls.control(side, panel === "detail")}
                    className={"viewer-glass viewer-zone viewer-" + side}
                    title={text}
                    aria-label={(side === "left" ? "左侧" : "右侧") + text}
                    onClick={() => {
                      move(next ? 1 : -1);
                      focusStage();
                    }}
                  >
                    <Icon name={side === "left" ? "previous" : "next"} />
                  </button>
                );
              })}
              {(panel === "list" || panel === "contextList") && (
                <PageList
                  edition={edition}
                  page={actual}
                  ads={ads}
                  jump={jump ?? String(actual + 1)}
                  select={(index) => {
                    goOriginal(index);
                    dismiss();
                  }}
                />
              )}
              <ViewerFooter {...tools} menus={menus} />
            </>
          )}
          {actions.notice}
        </div>
      </Modal>
      {removal.dialog}
      {trash.dialog}
      {drawerOpen && drawer && workId !== undefined && (
        <div
          className="viewer-detail"
          ref={detailHost}
          onKeyDown={(event) => {
            if (
              event.key === "Escape" &&
              !event.defaultPrevented &&
              event.target instanceof Element &&
              event.target
                .closest("dialog")
                ?.classList.contains("detail-drawer")
            ) {
              event.preventDefault();
              event.stopPropagation();
              if (!event.repeat) dismiss();
            }
          }}
        >
          <DetailDrawer
            {...drawer}
            tagsOnly={panel === "tags"}
            editionId={editionId}
            workId={workId}
            close={dismiss}
            openViewer={(_id, _title, page) => {
              dismiss();
              if (page !== undefined) goOriginal(page);
            }}
            openDetail={(id) => void close(() => drawer.openDetail(id), true)}
            onFilterTag={(tag) => void close(() => drawer.onFilterTag(tag))}
          />
        </div>
      )}
    </>
  );
}
