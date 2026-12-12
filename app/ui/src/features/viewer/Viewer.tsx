import { GlossTitle } from "../../components/GlossTitle";
import {
  useCallback,
  useEffect,
  useEffectEvent,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
  type Ref,
} from "react";
import { hasEditingMenu } from "../../components/editable";
import { Modal } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import {
  commands,
  toIpcError,
  type EditionId,
  type IpcError,
  type OpenEditionResult,
} from "../../ipc";
import { useResource } from "../../state/useResource";
import { useFeedback } from "../../state/feedback";
import { useUiPref } from "../../state/uiPrefs";
import { PageImage, usePageCache } from "./PageImage";
import { ReaderProgress } from "./ReaderProgress";
import { ReaderViewport, fitLabels } from "./ReaderViewport";
import { pageLabel, pagesIn, screenAt } from "./spread";

const reducedMotionQuery = "(prefers-reduced-motion: reduce)";
import "./viewer.css";
import { useControls } from "./useControls";
import { ImageInfo, usePageInfo, usePageActions } from "./PageActions";
import { PageList } from "./PageList";
import { Menu } from "./Menus";
const levels = [
  25, 33, 50, 67, 75, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400,
];
const fits = ["window", "width", "original"] as const;

function subscribeMotion(listener: () => void) {
  const media = window.matchMedia(reducedMotionQuery);
  media.addEventListener("change", listener);
  return () => media.removeEventListener("change", listener);
}

function reducedMotion() {
  return window.matchMedia(reducedMotionQuery).matches;
}

export type ViewerHandle = {
  saveProgress: () => Promise<void> | undefined;
};

export function Viewer({
  editionId,
  title = "查看器",
  previousSave,
  startPage,
  favoritesRevision,
  openFavorites,
  onClose,
  ref,
}: {
  editionId: EditionId;
  title?: string;
  previousSave?: Promise<void>;
  startPage?: number;
  favoritesRevision?: number;
  openFavorites?: () => void;
  onClose: (save?: Promise<void>) => void;
  ref?: Ref<ViewerHandle>;
}) {
  const { report } = useFeedback();
  const [edition, setEdition] = useState<OpenEditionResult>();
  const [error, setError] = useState<IpcError>();
  const [page, setPage] = useState(0);
  const [direction, setDirection] = useUiPref("reader.direction");
  const [fit, setFit] = useUiPref("reader.fit");
  const [spread, setSpread] = useUiPref("reader.spread");
  const [coverAlone, setCoverAlone] = useUiPref("reader.coverAlone");
  const [animation, setAnimation] = useUiPref("reader.animation");
  const [pinned, setPinned] = useUiPref("reader.pinned");
  const reduceMotion = useSyncExternalStore(subscribeMotion, reducedMotion);
  const [slide, setSlide] = useState<{
    first: number;
    side: "left" | "right";
  }>();
  const [jump, setJump] = useState<string>();
  const [fullscreen, setFullscreen] = useState(false);
  const controls = useControls(pinned === "true");
  const [panel, setPanel] = useState<
    "file" | "info" | "view" | "list" | "bookmarks"
  >();
  const [zoom, setZoom] = useState<number>();
  const [rotate, setRotate] = useState(0);
  const [landscapes, setLandscapes] = useState<ReadonlySet<number>>(
    () => new Set(),
  );
  const fullscreenTouched = useRef(false);
  const fullscreenPending = useRef(false);
  const closing = useRef(false);
  const stage = useRef<HTMLDivElement>(null);
  const currentPage = useRef(0);
  const debounce = useRef<ReturnType<typeof setTimeout>>(undefined);
  const progress = useRef<Promise<void>>(undefined);

  useEffect(() => {
    let active = true;
    async function open() {
      try {
        await previousSave;
        if (!active) return;
        const result = await commands.editionOpen({ editionId });
        if (!active) return;
        currentPage.current = Math.max(
          0,
          Math.min(startPage ?? result.startPage, result.pageCount - 1),
        );
        setPage(currentPage.current);
        setEdition(result);
      } catch (failure) {
        if (active) setError(toIpcError(failure));
      }
    }
    void open();
    return () => {
      active = false;
    };
  }, [editionId, previousSave, startPage]);

  useEffect(() => {
    let active = true;
    void commands.windowIsFullscreen().then(
      (value) => {
        if (active && !fullscreenTouched.current) setFullscreen(value);
      },
      (error: unknown) => {
        if (active) report(error);
      },
    );
    return () => {
      active = false;
    };
  }, [report]);

  useEffect(() => {
    stage.current?.focus({ preventScroll: true });
  }, []);

  function saveProgress() {
    const args = { editionId, page: currentPage.current };
    const write = async () => {
      try {
        await commands.progressSet(args);
      } catch (failure) {
        report(failure);
      }
    };
    // 顺序写入，保证较早的进度不会覆盖关闭时保存的页。
    const pending = progress.current ? progress.current.then(write) : write();
    progress.current = pending;
    void pending.then(() => {
      if (progress.current === pending) progress.current = undefined;
    });
    return pending;
  }

  const heartbeat = useEffectEvent(saveProgress);
  useEffect(() => {
    if (!edition || edition.pageCount === 0) return;
    const timer = setInterval(() => heartbeat(), 20_000);
    return () => {
      clearInterval(timer);
      clearTimeout(debounce.current);
    };
  }, [edition]);

  function flushProgress() {
    clearTimeout(debounce.current);
    return edition?.pageCount ? saveProgress() : undefined;
  }

  useImperativeHandle(ref, () => ({ saveProgress: flushProgress }));

  async function setWindowFullscreen(next: boolean) {
    if (fullscreenPending.current) return false;
    fullscreenPending.current = true;
    fullscreenTouched.current = true;
    try {
      await commands.windowSetFullscreen({ fullscreen: next });
      controls.reset();
      setFullscreen(next);
      return true;
    } catch (failure) {
      report(failure);
      return false;
    } finally {
      fullscreenPending.current = false;
    }
  }

  async function close(afterClose?: () => void) {
    if (closing.current || fullscreenPending.current) return;
    closing.current = true;
    if (fullscreen && !(await setWindowFullscreen(false))) {
      closing.current = false;
      return;
    }
    onClose(flushProgress());
    afterClose?.();
  }

  function dismiss() {
    setPanel(undefined);
    setJump(undefined);
    focusStage();
  }
  function toggle(next: NonNullable<typeof panel>) {
    if (panel === next) dismiss();
    else {
      setJump(undefined);
      setPanel(next);
    }
  }
  function escape() {
    if (panel) {
      dismiss();
      return;
    }
    if (fullscreenPending.current) return;
    if (fullscreen) void setWindowFullscreen(false);
    else void close();
  }

  const rtl = direction === "rtl";
  const count = edition?.pageCount ?? 0;
  const locate = useCallback(
    (index: number) =>
      screenAt(
        index,
        count,
        spread === "double",
        coverAlone === "true",
        landscapes,
      ),
    [count, coverAlone, landscapes, spread],
  );
  const screen = locate(page);
  const loadBookmarks = useCallback(
    () => commands.favoritesOfEdition({ editionId }),
    [editionId],
  );
  const bookmarks = useResource(loadBookmarks, favoritesRevision);
  const selected = bookmarks.value?.find((item) => item.page === screen.first);
  const [savingBookmark, setSavingBookmark] = useState(false);
  async function toggleBookmark() {
    if (savingBookmark || !count || !bookmarks.value) return;
    dismiss();
    setSavingBookmark(true);
    try {
      if (selected) await commands.favoritesRemove({ id: selected.id });
      else await commands.favoritesAdd({ editionId, page: screen.first });
      bookmarks.reload();
    } catch (error) {
      report(error);
    } finally {
      setSavingBookmark(false);
    }
  }
  const result = usePageInfo(editionId, screen.first, !!count);
  const image = () =>
    stage.current?.querySelector<HTMLImageElement>(
      ".viewer-page:first-child img",
    ) ?? null;
  const actions = usePageActions({ editionId, page: screen.first }, image);
  function changeZoom(step: number) {
    const scale = Number(stage.current?.dataset.scale) || 100;
    setZoom((value) => {
      const current = value ?? scale;
      return step > 0
        ? (levels.find((level) => level > current + 0.001) ?? value)
        : ([...levels].reverse().find((level) => level < current - 0.001) ??
            value);
    });
  }
  const wanted = useMemo(() => {
    if (!count) return [];
    if (spread === "single")
      return [page, page + 1, page + 2, page - 1, page - 2].filter(
        (index) => index >= 0 && index < count,
      );
    const current = locate(page);
    return [
      ...pagesIn(current),
      ...(current.last + 1 < count ? pagesIn(locate(current.last + 1)) : []),
      ...(current.first > 0 ? pagesIn(locate(current.first - 1)) : []),
    ];
  }, [count, locate, page, spread]);
  const confirmLandscape = useCallback((index: number) => {
    setLandscapes((known) =>
      known.has(index) ? known : new Set([...known, index]),
    );
  }, []);
  const load = usePageCache(edition, wanted, confirmLandscape);

  function go(target: number) {
    if (!count) return;
    const next = Math.max(0, Math.min(count - 1, target));
    const previous = currentPage.current;
    if (next === previous) return;
    const { first } = locate(next);
    setSlide(
      first === locate(previous).first
        ? undefined
        : {
            first,
            side: next > previous !== rtl ? "right" : "left",
          },
    );
    currentPage.current = next;
    setPage(next);
    clearTimeout(debounce.current);
    debounce.current = setTimeout(saveProgress, 500);
  }

  function move(offset: -1 | 1) {
    const { first, last } = locate(currentPage.current);
    const target = offset > 0 ? last + 1 : first - 1;
    if (target >= 0 && target < count) go(locate(target).first);
  }

  function cycleFit() {
    if (zoom) {
      setZoom(undefined);
      return;
    }
    setFit(fits[(fits.indexOf(fit) + 1) % fits.length]);
  }

  function toggleSpread() {
    setSlide(undefined);
    setSpread(spread === "single" ? "double" : "single");
  }

  function focusStage() {
    stage.current?.focus({ preventScroll: true });
  }

  function keyDown(event: KeyboardEvent) {
    const target = event.target;
    if (event.key === "Escape" && panel) {
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) dismiss();
      return;
    }
    if (event.key === "Tab") controls.wake();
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

  const slideClass =
    animation === "true" && !reduceMotion && slide?.first === screen.first
      ? ` viewer-slide-${slide.side}`
      : "";
  const label = (index: number) => pageLabel(locate(index), count);
  const name = result?.info?.name.split(/[\\/]/u).pop() ?? "…";
  const fitText = zoom ? zoom + "%" : fitLabels[fit];
  function option(
    text: string,
    checked: boolean,
    action: () => void,
    disabled = false,
  ) {
    return (
      <button
        key={text}
        type="button"
        role="menuitemcheckbox"
        aria-checked={checked}
        disabled={disabled}
        onClick={() => {
          action();
          dismiss();
        }}
      >
        {text}
      </button>
    );
  }
  const fullscreenLabel = fullscreen ? "退出全屏" : "全屏";
  const pinLabel = pinned === "true" ? "取消固定" : "固定工具栏";

  return (
    <Modal
      title="查看器"
      className="viewer"
      onClose={() => {
        if (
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
        onKeyDown={keyDown}
        onMouseMove={controls.move}
        onMouseLeave={controls.leave}
        onMouseDown={(e) => {
          if (e.target instanceof Element && e.target.closest("button"))
            e.preventDefault();
        }}
        onClickCapture={(e) => {
          if (
            e.target instanceof Element &&
            e.target.closest("button") &&
            e.detail > 0
          )
            focusStage();
        }}
      >
        {panel && <div className="viewer-dismiss" onClick={dismiss} />}
        <header
          className="viewer-toolbar viewer-glass"
          {...controls.control("top", !!panel && panel !== "list")}
        >
          <h2 title={count ? `${title} › ${name} [${label(page)}]` : title}>
            <span>
              <GlossTitle text={title} />
            </span>
            {selected && (
              <Icon
                name="bookmark"
                fill="currentColor"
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
                    {(["reveal", "clipboard", "copy"] as const).map(
                      (action, i) => (
                        <button
                          key={action}
                          type="button"
                          role="menuitem"
                          onClick={() => {
                            dismiss();
                            void actions.run(action);
                          }}
                        >
                          {["打开所在位置", "复制图片", "复制到…"][i]}
                        </button>
                      ),
                    )}
                  </Menu>
                )}
              </div>
              <div className="viewer-anchor">
                <button
                  type="button"
                  title="图像信息 (I)"
                  aria-expanded={panel === "info"}
                  onClick={() => toggle("info")}
                >
                  信息
                </button>
                {panel === "info" && (
                  <ImageInfo result={result} stage={stage} />
                )}
              </div>
              <div className="viewer-anchor">
                <button
                  type="button"
                  aria-haspopup="menu"
                  aria-expanded={panel === "bookmarks"}
                  onClick={() => toggle("bookmarks")}
                >
                  书签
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
                      {selected ? "取消收藏" : "收藏这一页"} <kbd>B</kbd>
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
                            go(item.page);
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
              <div className="viewer-anchor">
                <button
                  type="button"
                  aria-haspopup="menu"
                  aria-expanded={panel === "view"}
                  onClick={() => toggle("view")}
                >
                  视图
                </button>
                {panel === "view" && (
                  <Menu>
                    {fits.map((mode) =>
                      option(fitLabels[mode], fit === mode && !zoom, () => {
                        setFit(mode);
                        setZoom(undefined);
                      }),
                    )}
                    <hr />
                    {option("单页", spread === "single", () =>
                      setSpread("single"),
                    )}
                    {option("双页", spread === "double", () =>
                      setSpread("double"),
                    )}
                    {option(
                      "封面单独",
                      coverAlone === "true",
                      () => {
                        setSlide(undefined);
                        setCoverAlone(coverAlone === "true" ? "false" : "true");
                      },
                      spread === "single",
                    )}
                    <hr />
                    {option("从左到右", !rtl, () => setDirection("ltr"))}
                    {option("从右到左", rtl, () => setDirection("rtl"))}
                    {option("翻页动画", animation === "true", () => {
                      setSlide(undefined);
                      setAnimation(animation === "true" ? "false" : "true");
                    })}
                  </Menu>
                )}
              </div>
            </>
          )}
          <button
            type="button"
            title={fullscreenLabel + " (F11)"}
            aria-label={fullscreenLabel}
            onClick={() => void setWindowFullscreen(!fullscreen)}
          >
            <Icon name={fullscreen ? "exitFullscreen" : "fullscreen"} />
          </button>
          <button
            type="button"
            title="关闭 (Esc)"
            aria-label="关闭"
            onClick={() => void close()}
          >
            <Icon name="close" />
          </button>
        </header>
        <ReaderViewport
          zoom={zoom}
          rotate={rotate}
          onZoom={changeZoom}
          stage={stage}
          fit={fit}
          first={screen.first}
          rtl={rtl}
          ready={!!count}
          move={move}
        >
          {error ? (
            <p role="alert">{error.message}</p>
          ) : !edition ? (
            <p role="status">正在打开版本…</p>
          ) : count === 0 ? (
            <p role="status">这个版本没有可显示的页面</p>
          ) : (
            <div
              key={screen.first}
              className={`viewer-frame${slideClass}`}
              data-rotation={rotate}
            >
              <div className="viewer-spread">
                {pagesIn(screen).map((index) => (
                  <PageImage
                    key={index}
                    editionId={editionId}
                    page={index}
                    load={load}
                    focusStage={focusStage}
                  />
                ))}
              </div>
            </div>
          )}
        </ReaderViewport>
        {!!count && edition && (
          <>
            {(["left", "right"] as const).map((side) => {
              const next = (side === "left") === rtl;
              const text = next ? "下一页" : "上一页";
              return (
                <button
                  type="button"
                  key={side}
                  {...controls.control(side)}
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
            {panel === "list" && (
              <PageList
                edition={edition}
                page={page}
                jump={jump ?? String(page + 1)}
                select={(index) => {
                  go(index);
                  dismiss();
                }}
              />
            )}
            <footer
              className="viewer-progress viewer-glass"
              {...controls.control("bottom", panel === "list")}
            >
              <button
                type="button"
                title="打开所在位置"
                aria-label="打开所在位置"
                onClick={() => void actions.run("reveal")}
              >
                <Icon name="folder" />
              </button>
              <button
                type="button"
                title="页面列表 (G)"
                aria-label="页面列表"
                aria-expanded={panel === "list"}
                onClick={() => toggle("list")}
              >
                <Icon name="list" />
              </button>
              <div className="viewer-group">
                <button
                  type="button"
                  aria-label="缩小"
                  title="缩小 (Ctrl+-)"
                  disabled={zoom === 25}
                  onClick={() => changeZoom(-1)}
                >
                  <Icon name="minus" />
                </button>
                <button
                  type="button"
                  className="viewer-fit-button"
                  aria-label={"切换适应方式，当前" + fitText}
                  title="切换适应方式 (F)"
                  onClick={cycleFit}
                >
                  <Icon name="search" />
                  {fitText}
                </button>
                <button
                  type="button"
                  aria-label="放大"
                  title="放大 (Ctrl+=)"
                  disabled={zoom === 400}
                  onClick={() => changeZoom(1)}
                >
                  <Icon name="plus" />
                </button>
              </div>
              <button
                type="button"
                title="旋转 (R)"
                aria-label="旋转"
                onClick={() => setRotate((v) => (v + 90) % 360)}
              >
                <Icon name="rotate" />
              </button>
              <div className="viewer-group">
                <button
                  type="button"
                  title="上一页"
                  aria-label="上一页"
                  onClick={() => move(-1)}
                >
                  <Icon name={rtl ? "next" : "previous"} />
                </button>
                <button
                  type="button"
                  title="下一页"
                  aria-label="下一页"
                  onClick={() => move(1)}
                >
                  <Icon name={rtl ? "previous" : "next"} />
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
              <button
                type="button"
                title={pinLabel}
                aria-label={pinLabel}
                aria-pressed={pinned === "true"}
                onClick={() => setPinned(pinned === "true" ? "false" : "true")}
              >
                <Icon name="pin" />
              </button>
            </footer>
          </>
        )}
        {actions.notice}
      </div>
    </Modal>
  );
}
