import { perfStart, type PerfTimer } from "../../state/perfDiag";
import {
  ContextMenu,
  type MenuAnchor,
  type MenuItem,
  type MenuAction,
} from "../../components/ContextMenu";
import { Kbd } from "../../components/Kbd";
import { Rating } from "../../components/Rating";
import { DetailDrawer } from "../detail/DetailDrawer";
import { useReaderWindow, WindowButtons } from "./ReaderWindow";
import { GlossTitle } from "../../components/GlossTitle";
import {
  type ComponentProps,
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
  type WorkId,
  type IpcError,
  type OpenEditionResult,
} from "../../ipc";
import { useResource } from "../../state/useResource";
import { useAdRemoval } from "../ads/useAdRemoval";
import { useFeedback } from "../../state/feedback";
import { useUiPref } from "../../state/uiPrefs";
import { PageImage, usePageCache, useDisplayedScreen } from "./PageImage";
import { ReaderProgress } from "./ReaderProgress";
import { ReaderViewport, fitLabels } from "./ReaderViewport";
import { pageLabel, pagesIn, screenAt } from "./spread";

const reducedMotionQuery = "(prefers-reduced-motion: reduce)";
import "./viewer.css";
import { useControls } from "./useControls";
import { ImageInfo, usePageInfo, usePageActions } from "./PageActions";
import { PageList } from "./PageList";
import { Hint, Menu } from "./Menus";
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
    "workId" | "close" | "openViewer"
  > & { onChanged: (id: WorkId) => void };
  openFavorites?: () => void;
  onClose: (save?: Promise<void>) => void;
  ref?: Ref<ViewerHandle>;
}) {
  const { report } = useFeedback();
  const [edition, setEdition] = useState<OpenEditionResult>();
  const [error, setError] = useState<IpcError>();
  const [rawPage, setPage] = useState(0);
  const [showAds, setShowAds] = useUiPref("reader.showAds");
  const [savedAds, setAds] = useState<ReadonlySet<number>>(new Set());
  const [marking, setMarking] = useState<{ page: number; marked: boolean }>();
  // 只覆盖正在操作的这一页，后台检查返回的其他页仍然有效。
  const ads = useMemo(() => {
    if (!marking) return savedAds;
    const next = new Set(savedAds);
    if (marking.marked) next.add(marking.page);
    else next.delete(marking.page);
    return next;
  }, [savedAds, marking]);
  const [checkedEdition, setCheckedEdition] = useState<OpenEditionResult>();
  const adRevision = useRef(0);
  // 检查和手工操作可能交错完成。发生交错时重读已提交的标记，
  // 避免迟到的响应覆盖用户决定或遗漏其他页的新命中。
  const applyAds = useCallback(
    async (started: number, pages: number[]) => {
      const revision = ++adRevision.current;
      const latest =
        started === revision - 1
          ? pages
          : await commands.adsPages({ editionId });
      if (revision === adRevision.current) setAds(new Set(latest));
    },
    [editionId],
  );
  useEffect(() => {
    if (!edition) return;
    let active = true;
    const release = () => {
      if (active) setCheckedEdition(edition);
    };
    const timeout = window.setTimeout(release, 2000);
    const started = adRevision.current;
    void commands
      .adsCheck({ editionId })
      .then((pages) => {
        if (active) return applyAds(started, pages);
      })
      .catch((error) => {
        if (active) report(error);
      })
      .finally(release);
    return () => {
      window.clearTimeout(timeout);
      active = false;
    };
  }, [edition, editionId, report, applyAds]);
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
  const [panel, setPanel] = useState<
    | "file"
    | "info"
    | "contextDetail"
    | "contextInfo"
    | "contextList"
    | "list"
    | "bookmarks"
    | "rating"
    | "detail"
    | "context"
  >();
  const contextOpen =
    panel === "context" ||
    panel === "contextInfo" ||
    panel === "contextList" ||
    panel === "contextDetail";
  const controls = useControls(pinned === "true", contextOpen);
  const [anchor, setAnchor] = useState<MenuAnchor>();
  const workId = edition?.workId;
  const readWork = useCallback(
    async () =>
      workId === undefined ? undefined : commands.workGet({ workId }),
    [workId],
  );
  const work = useResource(readWork, drawer?.refresh);
  const rating = work.value?.card.rating ?? null;
  const [savingRating, setSavingRating] = useState(false);
  async function rate(value: number | null) {
    if (workId === undefined || savingRating) return;
    setSavingRating(true);
    try {
      await commands.workSetRating({ workId, rating: value });
      work.update(
        (detail) =>
          detail && {
            ...detail,
            card: { ...detail.card, rating: value },
            ratingSource: value === null ? null : "manual",
          },
      );
      drawer?.onChanged(workId);
      if (value === null) work.reload();
    } catch (error) {
      report(error);
    } finally {
      setSavingRating(false);
    }
  }
  const [zoom, setZoom] = useState<number>();
  const [rotate, setRotate] = useState(0);
  const [landscapes, setLandscapes] = useState<ReadonlySet<number>>(
    () => new Set(),
  );
  const fullscreenTouched = useRef(false);
  const fullscreenPending = useRef(false);
  const closing = useRef(false);
  const stage = useRef<HTMLDivElement>(null);
  const detailHost = useRef<HTMLDivElement>(null);
  const currentPage = useRef(0);
  // 子页面在布局阶段读取同一次翻页的起点（双页共用），避免重试沿用旧时间。
  const turnStart = useRef<PerfTimer | undefined>(undefined);
  const debounce = useRef<ReturnType<typeof setTimeout>>(undefined);
  const progress = useRef<Promise<boolean>>(undefined);

  useEffect(() => {
    let active = true;
    async function open() {
      try {
        await previousSave;
        if (!active) return;
        // 先应用已有标记，不等后台解码才隐藏已知广告。
        const [result, known] = await Promise.all([
          commands.editionOpen({ editionId }),
          commands.adsPages({ editionId }).catch(() => []),
        ]);
        if (!active) return;
        currentPage.current = Math.max(
          0,
          Math.min(startPage ?? result.startPage, result.pageCount - 1),
        );
        setPage(currentPage.current);
        setAds(new Set(known));
        setLandscapes(new Set());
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

  const refreshing = useRef(false);
  const refreshRevision = drawer?.refresh;
  const lastRevision = useRef(refreshRevision);
  useEffect(() => {
    if (lastRevision.current === refreshRevision || !edition) return;
    lastRevision.current = refreshRevision;
    if (refreshing.current) return;
    let active = true;
    void commands.editionPreview({ editionId }).then(
      (updated) => {
        if (!active || refreshing.current || updated.rev === edition.rev)
          return;
        setLandscapes(new Set());
        setEdition(updated);
        setPage(
          Math.max(0, Math.min(currentPage.current, updated.pageCount - 1)),
        );
      },
      (failure) => {
        if (active) report(failure);
      },
    );
    return () => {
      active = false;
    };
  }, [refreshRevision, edition, editionId, report]);
  const [retryRefresh, setRetryRefresh] = useState<() => void>();
  function saveProgress() {
    if (refreshing.current) return;
    const args = { editionId, page: currentPage.current };
    const write = async () => {
      if (refreshing.current) return false;
      try {
        await commands.progressSet(args);
        return true;
      } catch (failure) {
        report(failure);
        return false;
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

  useImperativeHandle(ref, () => ({
    saveProgress: () => flushProgress()?.then(() => undefined),
  }));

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

  async function close(afterClose?: () => void, waitForSave = false) {
    if (closing.current || fullscreenPending.current) return;
    closing.current = true;
    if (fullscreen && !(await setWindowFullscreen(false))) {
      closing.current = false;
      return;
    }
    const save = flushProgress();
    if (waitForSave && save && !(await save)) {
      closing.current = false;
      return;
    }
    onClose(save?.then(() => undefined));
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
    // 侧键不会触发原生 Esc，先让抽屉上层的对话框自行处理取消。
    const nested = detailHost.current?.querySelector(
      "dialog[open]:not(.detail-drawer)",
    );
    if (nested) {
      nested.dispatchEvent(new Event("cancel", { cancelable: true }));
      return;
    }
    if (panel) {
      dismiss();
      return;
    }
    if (fullscreenPending.current) return;
    if (fullscreen) void setWindowFullscreen(false);
    else void close();
  }

  const rtl = direction === "rtl";
  // 仅导航和布局用连续页码，所有 IPC、缓存和收藏都保留原始索引。
  const visible = useMemo(
    () =>
      Array.from({ length: edition?.pageCount ?? 0 }, (_, i) => i).filter(
        (i) => showAds === "true" || !ads.has(i),
      ),
    [edition, showAds, ads],
  );
  const count = visible.length;
  const indexOfPage = useCallback(
    (raw: number) => {
      const i = visible.findIndex((n) => n >= raw);
      return i < 0 ? Math.max(0, count - 1) : i;
    },
    [visible, count],
  );
  const page = useMemo(() => indexOfPage(rawPage), [indexOfPage, rawPage]);
  const actual = visible[page] ?? rawPage;
  if (actual !== rawPage && marking?.page !== rawPage) setPage(actual);
  useEffect(() => {
    currentPage.current = actual;
  }, [actual]);
  const displayLandscapes = useMemo(
    () =>
      new Set(visible.flatMap((raw, i) => (landscapes.has(raw) ? [i] : []))),
    [visible, landscapes],
  );

  const locate = useCallback(
    (index: number) =>
      screenAt(
        index,
        count,
        spread === "double",
        coverAlone === "true",
        displayLandscapes,
      ),
    [count, coverAlone, displayLandscapes, spread],
  );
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
  const waitFrom =
    edition && checkedEdition !== edition && showAds === "false"
      ? edition.pageCount - 10
      : Infinity;
  const rawWanted = useMemo(
    () => wanted.map((i) => visible[i]).filter((raw) => raw < waitFrom),
    [wanted, visible, waitFrom],
  );

  const screen = locate(page);
  const requestedScreen = useMemo(
    () =>
      count
        ? pagesIn({ first: screen.first, last: screen.last }).map(
            (i) => visible[i],
          )
        : [],
    [count, screen.first, screen.last, visible],
  );
  const blocked = requestedScreen.some((raw) => raw >= waitFrom);
  const load = usePageCache(
    edition,
    requestedScreen,
    rawWanted,
    confirmLandscape,
  );
  const displayedScreen = useDisplayedScreen(
    edition,
    requestedScreen,
    blocked,
    load,
    turnStart,
  );
  const pictures = displayedScreen.pictures;
  const firstPage = pictures?.[0]?.page ?? requestedScreen[0] ?? 0;
  const transitioning = displayedScreen.pending && !!pictures?.length;
  const pageUnavailable = !pictures?.length;

  async function toggleAd() {
    if (!count || marking || (pageUnavailable && !blocked)) return;
    dismiss();
    const marked = !ads.has(firstPage);
    setMarking({ page: firstPage, marked });
    setCheckedEdition(edition);
    const started = adRevision.current;
    try {
      const change = marked ? commands.adsMark : commands.adsUnmark;
      await applyAds(started, await change({ editionId, page: firstPage }));
    } catch (error) {
      report(error);
    } finally {
      setMarking(undefined);
    }
  }
  function goOriginal(raw: number) {
    if (showAds === "false" && ads.has(raw)) {
      setShowAds("true");
      currentPage.current = raw;
      turnStart.current = perfStart();
      setPage(raw);
      clearTimeout(debounce.current);
      debounce.current = setTimeout(saveProgress, 500);
    } else go(indexOfPage(raw));
  }
  const loadBookmarks = useCallback(
    () => commands.favoritesOfEdition({ editionId }),
    [editionId],
  );
  const bookmarks = useResource(loadBookmarks, favoritesRevision);
  const selected = bookmarks.value?.find((item) => item.page === firstPage);
  const [savingBookmark, setSavingBookmark] = useState(false);
  async function toggleBookmark() {
    if (pageUnavailable || savingBookmark || !count || !bookmarks.value) return;
    dismiss();
    setSavingBookmark(true);
    try {
      if (selected) {
        await commands.favoritesRemove({ id: selected.id });
        bookmarks.update((items) =>
          items.filter((item) => item.id !== selected.id),
        );
      } else {
        const { id } = await commands.favoritesAdd({
          editionId,
          page: firstPage,
        });
        bookmarks.update((items) =>
          items.some((item) => item.id === id)
            ? items
            : [...items, { id, page: firstPage }],
        );
      }
      actions.notify(selected ? "已取消收藏" : "已收藏这一页");
      bookmarks.reload();
    } catch (error) {
      report(error);
    } finally {
      setSavingBookmark(false);
    }
  }
  const result = usePageInfo(
    editionId,
    firstPage,
    !pageUnavailable ? edition?.rev : undefined,
  );
  const image = () =>
    stage.current?.querySelector<HTMLImageElement>(
      ".viewer-page:first-child img",
    ) ?? null;
  const actions = usePageActions({ editionId, page: firstPage }, image);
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
  function go(target: number) {
    if (!count) return;
    const next = Math.max(0, Math.min(count - 1, target));
    const previous = indexOfPage(currentPage.current);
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
    currentPage.current = visible[next];
    turnStart.current = perfStart();
    setPage(visible[next]);
    clearTimeout(debounce.current);
    debounce.current = setTimeout(saveProgress, 500);
  }

  function move(offset: -1 | 1) {
    const { first, last } = locate(indexOfPage(currentPage.current));
    const target = offset > 0 ? last + 1 : first - 1;
    if (target >= 0 && target < count) go(locate(target).first);
  }

  const nextFit = zoom ? fit : fits[(fits.indexOf(fit) + 1) % fits.length];
  function cycleFit() {
    setZoom(undefined);
    setFit(nextFit);
  }
  const spreadMode = spread === "single" ? 0 : coverAlone === "true" ? 2 : 1;
  const spreadLabels = ["单页", "双页", "双页（封面单独）"];
  const nextSpread = (spreadMode + 1) % 3;
  function selectSpread(mode: number) {
    setSlide(undefined);
    setSpread(mode === 0 ? "single" : "double");
    setCoverAlone(mode === 2 ? "true" : "false");
  }
  function toggleSpread() {
    selectSpread(nextSpread);
  }

  function focusStage() {
    stage.current?.focus({ preventScroll: true });
  }

  function keyDown(event: KeyboardEvent) {
    if (event.defaultPrevented || panel === "context") return;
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

  const slideClass =
    animation === "true" && !reduceMotion && slide?.first === screen.first
      ? ` viewer-slide-${slide.side}`
      : "";
  const label = (index: number) => pageLabel(locate(index), count);
  const name = result?.info?.name.split(/[\\/]/u).pop() ?? "…";
  const fitText = zoom ? zoom + "%" : fitLabels[fit];
  const frameless = useReaderWindow(fullscreen, escape, (offset) =>
    move(rtl ? (offset === 1 ? -1 : 1) : offset),
  );
  async function refreshAfterRemoval(planned: number[], failed = false) {
    const previous = currentPage.current;
    const oldCount = edition?.pageCount ?? 0;
    ++adRevision.current;
    setEdition(undefined);
    setAds(new Set());
    setLandscapes(new Set());
    bookmarks.update(() => []);
    async function refresh() {
      setRetryRefresh(undefined);
      setError(undefined);
      try {
        const updated = await commands.editionPreview({ editionId });
        // 目录按确认顺序逐张回收，中途失败时只迁移已经移走的前缀。
        const deleted = failed
          ? planned.slice(0, Math.max(0, oldCount - updated.pageCount))
          : planned;
        const next = previous - deleted.filter((p) => p < previous).length;
        currentPage.current = Math.max(
          0,
          Math.min(updated.pageCount - 1, next),
        );
        setPage(currentPage.current);
        bookmarks.reload();
        setEdition(updated);
        refreshing.current = false;
      } catch (failure) {
        setError(toIpcError(failure));
        setRetryRefresh(() => () => void refresh());
      }
    }
    await refresh();
  }
  const removal = useAdRemoval(
    editionId,
    refreshAfterRemoval,
    async () => {
      refreshing.current = true;
      clearTimeout(debounce.current);
      await progress.current;
    },
    (pages) => refreshAfterRemoval(pages, true),
  );
  const adLabel = ads.has(firstPage) ? "取消广告标记" : "标记为广告页";
  const runFile = (action: Parameters<typeof actions.run>[0]) => {
    if (!pageUnavailable) void actions.run(action);
  };
  const fileItems: MenuAction[] = [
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
      run: () => {
        setSlide(undefined);
        setCoverAlone(coverAlone === "true" ? "false" : "true");
      },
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
      run: () => {
        setSlide(undefined);
        setAnimation(animation === "true" ? "false" : "true");
      },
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
  const fullscreenLabel = fullscreen ? "退出全屏" : "全屏";
  const pinLabel = pinned === "true" ? "取消固定" : "固定工具栏";

  const favoriteLabel = selected ? "取消收藏" : "收藏这一页";
  const previousKey = rtl ? "→" : "←";
  const nextKey = rtl ? "←" : "→";
  const togglePin = () => setPinned(pinned === "true" ? "false" : "true");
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
        ...[1, 2, 3, 4, 5].map((stars) => ({
          label: "★" + stars,
          checked: rating === stars * 2,
          run: () => void rate(stars * 2),
        })),
        { label: "清除评分", run: () => void rate(null) },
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
        ...fileItems,
        {
          label: "删除这个版本的广告页",
          disabled: !ads.size || !!marking || removal.busy,
          run: removal.start,
        },
        { label: "图像信息", shortcut: "I", run: () => toggle("contextInfo") },
      ],
    },
    {
      label: "作品详情",
      disabled: !drawer || workId === undefined,
      run: () => toggle("contextDetail"),
    },
    {
      separator: true,
      label: fullscreenLabel,
      shortcut: "F11",
      run: () => void setWindowFullscreen(!fullscreen),
    },
    { label: "固定控件", checked: pinned === "true", run: togglePin },
    {
      separator: true,
      label: "关闭阅读器",
      shortcut: "Esc",
      run: () => void close(),
    },
  ];
  return (
    <>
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
            if (e.target instanceof Element && e.target.closest("button"))
              e.preventDefault();
          }}
          onClickCapture={(e) => {
            if (
              panel !== "context" &&
              e.target instanceof Element &&
              e.target.closest("button") &&
              e.detail > 0
            )
              focusStage();
          }}
        >
          {panel && <div className="viewer-dismiss" onClick={dismiss} />}
          <header
            data-tauri-drag-region={frameless ? "" : undefined}
            className="viewer-toolbar viewer-glass"
            {...controls.control(
              "top",
              panel === "file" ||
                panel === "info" ||
                panel === "bookmarks" ||
                panel === "detail",
            )}
          >
            <h2
              data-tauri-drag-region={frameless ? "" : undefined}
              title={count ? `${title} › ${name} [${label(page)}]` : title}
            >
              <span>
                <GlossTitle text={title} />
              </span>
              {selected && (
                <Icon
                  name="star"
                  className="favorite-star"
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
                      {fileItems.map((item) => (
                        <button
                          key={item.label}
                          type="button"
                          role="menuitem"
                          onClick={() => {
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
              <button
                type="button"
                disabled={!drawer || workId === undefined}
                onClick={() => toggle("detail")}
              >
                详情
              </button>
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
            <button
              type="button"
              aria-label="关闭"
              onClick={() => void close()}
            >
              <Icon name="close" />
              <Hint text="关闭" keys="Esc" />
            </button>
          </header>
          {panel === "context" && anchor && (
            <ContextMenu
              label="阅读器菜单"
              anchor={anchor}
              items={contextItems}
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
            ready={!!count}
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
              <footer
                className="viewer-progress viewer-glass"
                {...controls.control(
                  "bottom",
                  panel === "list" || panel === "rating" || panel === "detail",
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
                      text={
                        "当前：" +
                        fitText +
                        "，点击切换为 " +
                        fitLabels[nextFit]
                      }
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
                    aria-label={
                      "阅读方向，当前" + (rtl ? "从右到左" : "从左到右")
                    }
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
                    <Icon
                      name="star"
                      fill={selected ? "currentColor" : "none"}
                    />
                    <Hint text={favoriteLabel} keys="B" />
                  </button>
                  <div className="viewer-anchor">
                    <button
                      type="button"
                      aria-label="评分"
                      aria-expanded={panel === "rating"}
                      onClick={() => toggle("rating")}
                    >
                      <Icon
                        name="heart"
                        fill={rating !== null ? "var(--heart)" : "none"}
                        stroke={
                          rating !== null ? "var(--heart)" : "currentColor"
                        }
                      />
                      {rating}
                      <Hint text="评分" />
                    </button>
                    {panel === "rating" && (
                      <div
                        className="viewer-rating viewer-glass"
                        ref={(node) => {
                          if (node && !node.contains(document.activeElement))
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
                            fromFolder={work.value?.ratingSource === "folder"}
                            onChange={(value) => void rate(value)}
                          />
                        )}
                      </div>
                    )}
                  </div>
                </div>
                <div className="viewer-group">
                  <button
                    type="button"
                    aria-label="上一页"
                    onClick={() => move(-1)}
                  >
                    <Icon name={rtl ? "next" : "previous"} />
                    <Hint text="上一页" keys={previousKey} />
                  </button>
                  <button
                    type="button"
                    aria-label="下一页"
                    onClick={() => move(1)}
                  >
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
            </>
          )}
          {actions.notice}
        </div>
      </Modal>
      {removal.dialog}
      {(panel === "detail" || panel === "contextDetail") &&
        drawer &&
        workId !== undefined && (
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
                dismiss();
              }
            }}
          >
            <DetailDrawer
              {...drawer}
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
