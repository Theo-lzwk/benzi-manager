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
  type MouseEvent,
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
import { useFeedback } from "../../state/feedback";
import { useUiPref } from "../../state/uiPrefs";
import { PageImage, usePageCache } from "./PageImage";
import { ReaderProgress } from "./ReaderProgress";
import { ReaderViewport, fitLabels } from "./ReaderViewport";
import { pageLabel, pagesIn, screenAt } from "./spread";

const reducedMotionQuery = "(prefers-reduced-motion: reduce)";
const fullscreenEdgeHeight = 48;
const fits = ["window", "width", "original"] as const;
const fitIcons = {
  window: "fitWindow",
  width: "fitWidth",
  original: "fitOriginal",
} as const;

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
  onClose,
  ref,
}: {
  editionId: EditionId;
  title?: string;
  previousSave?: Promise<void>;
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
  const [windowControlsHidden, setWindowControlsHidden] = useState(false);
  const [hoveredEdge, setHoveredEdge] = useState<"toolbar" | "progress">();
  const [focusedControls, setFocusedControls] = useState<
    "toolbar" | "progress"
  >();
  const [cursorMoving, setCursorMoving] = useState(false);
  const [draggingProgress, setDraggingProgress] = useState(false);
  const [landscapes, setLandscapes] = useState<ReadonlySet<number>>(
    () => new Set(),
  );
  const fullscreenTouched = useRef(false);
  const fullscreenPending = useRef(false);
  const closing = useRef(false);
  const toolbar = useRef<HTMLElement>(null);
  const progressBar = useRef<HTMLElement>(null);
  const hideTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const cursorTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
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
        currentPage.current = result.startPage;
        setPage(result.startPage);
        setEdition(result);
      } catch (failure) {
        if (active) setError(toIpcError(failure));
      }
    }
    void open();
    return () => {
      active = false;
    };
  }, [editionId, previousSave]);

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

  const scheduleHide = useCallback(() => {
    clearTimeout(hideTimer.current);
    if (fullscreen || pinned === "true" || draggingProgress) return;
    hideTimer.current = setTimeout(() => {
      const focused = document.activeElement;
      if (
        !toolbar.current?.contains(focused) &&
        !progressBar.current?.contains(focused)
      )
        setWindowControlsHidden(true);
    }, 2000);
  }, [draggingProgress, fullscreen, pinned]);

  useEffect(() => {
    scheduleHide();
    return () => clearTimeout(hideTimer.current);
  }, [scheduleHide]);

  useEffect(() => () => clearTimeout(cursorTimer.current), []);

  function wakeToolbar() {
    if (fullscreen) return;
    setWindowControlsHidden(false);
    scheduleHide();
  }

  function clearPointer() {
    clearTimeout(cursorTimer.current);
    setHoveredEdge(undefined);
    setCursorMoving(false);
  }

  function movePointer(event: MouseEvent<HTMLDivElement>) {
    if (!fullscreen) {
      wakeToolbar();
      return;
    }
    const { top, bottom } = event.currentTarget.getBoundingClientRect();
    const topHeight = Math.max(
      fullscreenEdgeHeight,
      toolbar.current?.offsetHeight ?? 0,
    );
    setHoveredEdge(
      event.clientY - top < topHeight
        ? "toolbar"
        : event.clientY >= bottom - fullscreenEdgeHeight
          ? "progress"
          : undefined,
    );
    clearTimeout(cursorTimer.current);
    setCursorMoving(true);
    cursorTimer.current = setTimeout(() => setCursorMoving(false), 1000);
  }

  async function setWindowFullscreen(next: boolean) {
    if (fullscreenPending.current) return false;
    fullscreenPending.current = true;
    fullscreenTouched.current = true;
    try {
      await commands.windowSetFullscreen({ fullscreen: next });
      clearPointer();
      setWindowControlsHidden(false);
      setFullscreen(next);
      return true;
    } catch (failure) {
      report(failure);
      return false;
    } finally {
      fullscreenPending.current = false;
    }
  }

  async function close() {
    if (closing.current || fullscreenPending.current) return;
    closing.current = true;
    if (fullscreen && !(await setWindowFullscreen(false))) {
      closing.current = false;
      return;
    }
    onClose(flushProgress());
  }

  function escape() {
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
    if (
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      (target instanceof Element &&
        target.closest("input, textarea, select")) ||
      hasEditingMenu(target) ||
      (event.key === " " && target instanceof HTMLButtonElement)
    )
      return;

    const key = event.key.toLowerCase();
    if (
      fit === "original" &&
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
        if (count && /^\d$/u.test(event.key)) setJump(event.key);
        else return;
    }
    event.preventDefault();
    event.stopPropagation();
  }

  const slideClass =
    animation === "true" && !reduceMotion && slide?.first === screen.first
      ? ` viewer-slide-${slide.side}`
      : "";
  const unpinned = pinned === "false";
  const toolbarHidden =
    unpinned &&
    (fullscreen
      ? hoveredEdge !== "toolbar" &&
        focusedControls !== "toolbar" &&
        jump === undefined
      : windowControlsHidden);
  const progressHidden =
    unpinned &&
    (fullscreen
      ? hoveredEdge !== "progress" &&
        focusedControls !== "progress" &&
        !draggingProgress
      : windowControlsHidden);
  const cursorHidden = fullscreen
    ? !hoveredEdge && !cursorMoving && !draggingProgress
    : unpinned && windowControlsHidden;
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
        data-hidden={cursorHidden}
        onKeyDownCapture={wakeToolbar}
        onKeyDown={keyDown}
        onMouseMove={movePointer}
        onMouseLeave={clearPointer}
      >
        <header
          className="viewer-toolbar"
          ref={toolbar}
          data-hidden={toolbarHidden}
          onFocus={() => {
            setFocusedControls("toolbar");
            wakeToolbar();
          }}
          onMouseDown={(event) => {
            if (
              fullscreen &&
              event.target instanceof Element &&
              event.target.closest("button")
            )
              event.preventDefault();
          }}
          onClickCapture={(event) => {
            if (
              event.detail > 0 &&
              event.target instanceof Element &&
              event.target.closest("button")
            ) {
              focusStage();
              wakeToolbar();
            }
          }}
          onBlur={(event) => {
            if (!event.currentTarget.contains(event.relatedTarget)) {
              setFocusedControls(undefined);
              scheduleHide();
            }
          }}
        >
          <h2 title={title}>{title}</h2>
          {!!count && (
            <>
              {jump === undefined ? (
                <button
                  type="button"
                  title="跳转页码"
                  onClick={() => setJump(String(page + 1))}
                >
                  {pageLabel(screen, count)}
                </button>
              ) : (
                <form
                  onSubmit={(event) => {
                    event.preventDefault();
                    const target = Number(jump);
                    if (
                      !Number.isInteger(target) ||
                      target < 1 ||
                      target > count
                    )
                      return;
                    go(target - 1);
                    setJump(undefined);
                    focusStage();
                  }}
                >
                  <input
                    autoFocus
                    type="number"
                    aria-label="跳转页码"
                    min={1}
                    max={count}
                    required
                    value={jump}
                    onChange={(event) => setJump(event.currentTarget.value)}
                    onBlur={() => setJump(undefined)}
                  />
                  <span> / {count}</span>
                </form>
              )}
              <button
                type="button"
                aria-label={`切换适应方式，当前${fitLabels[fit]}`}
                title={`切换适应方式 (F) · 当前${fitLabels[fit]}`}
                onClick={cycleFit}
              >
                <Icon name={fitIcons[fit]} />
              </button>
              <button
                type="button"
                aria-label={spread === "double" ? "双页" : "单页"}
                title={`切换单页或双页 (D) · 当前${spread === "double" ? "双页" : "单页"}`}
                onClick={toggleSpread}
              >
                <Icon
                  name={spread === "double" ? "doublePage" : "singlePage"}
                />
              </button>
              <button
                type="button"
                title="封面单独"
                aria-label="封面单独"
                aria-pressed={coverAlone === "true"}
                disabled={spread === "single"}
                onClick={() => {
                  setSlide(undefined);
                  setCoverAlone(coverAlone === "true" ? "false" : "true");
                }}
              >
                <Icon name="coverAlone" />
              </button>
              <button
                type="button"
                aria-label="切换阅读方向"
                title={`切换阅读方向 · 当前${rtl ? "从右到左" : "从左到右"}`}
                onClick={() => setDirection(rtl ? "ltr" : "rtl")}
              >
                <Icon name={rtl ? "arrowLeft" : "arrow"} />
              </button>
              <button
                type="button"
                title="翻页动画"
                aria-label="翻页动画"
                aria-pressed={animation === "true"}
                onClick={() => {
                  setSlide(undefined);
                  setAnimation(animation === "true" ? "false" : "true");
                }}
              >
                <Icon name="pageAnimation" />
              </button>
            </>
          )}
          <button
            type="button"
            title={`${fullscreenLabel} (F11)`}
            aria-label={fullscreenLabel}
            onClick={() => {
              void setWindowFullscreen(!fullscreen);
            }}
          >
            <Icon name={fullscreen ? "exitFullscreen" : "fullscreen"} />
          </button>
          <button
            type="button"
            title={pinLabel}
            aria-label={pinLabel}
            aria-pressed={pinned === "true"}
            onClick={() => {
              setWindowControlsHidden(false);
              setPinned(pinned === "true" ? "false" : "true");
            }}
          >
            <Icon name="pin" />
          </button>
          <button
            type="button"
            title="关闭 (Esc)"
            aria-label="关闭"
            onClick={() => {
              void close();
            }}
          >
            <Icon name="close" />
          </button>
        </header>
        <ReaderViewport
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
            <div key={screen.first} className={`viewer-spread${slideClass}`}>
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
          )}
        </ReaderViewport>
        {!!count && (
          <ReaderProgress
            ref={progressBar}
            hidden={progressHidden}
            onFocus={() => {
              setFocusedControls("progress");
              wakeToolbar();
            }}
            onBlur={() => {
              setFocusedControls(undefined);
              scheduleHide();
            }}
            onDragStart={() => {
              setDraggingProgress(true);
              wakeToolbar();
            }}
            onDragEnd={() => {
              setDraggingProgress(false);
              if (progressBar.current?.contains(document.activeElement))
                focusStage();
              wakeToolbar();
            }}
            page={page}
            count={count}
            rtl={rtl}
            go={go}
          />
        )}
      </div>
    </Modal>
  );
}
