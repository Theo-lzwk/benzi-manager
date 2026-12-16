import { perfStart, type PerfTimer } from "../../state/perfDiag";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type RefObject,
} from "react";
import { usePageCache, useDisplayedScreen } from "./PageImage";
import type { useReaderAds } from "./useReaderAds";
import { useUiPref } from "../../state/uiPrefs";
import { pageLabel, pagesIn, screenAt } from "./spread";

const reducedMotionQuery = "(prefers-reduced-motion: reduce)";
const levels = [
  25, 33, 50, 67, 75, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400,
];
export const fits = ["window", "width", "original"] as const;

function subscribeMotion(listener: () => void) {
  const media = window.matchMedia(reducedMotionQuery);
  media.addEventListener("change", listener);
  return () => media.removeEventListener("change", listener);
}

function reducedMotion() {
  return window.matchMedia(reducedMotionQuery).matches;
}

export function useReaderPages(
  {
    edition,
    rawPage,
    setPage,
    currentPage,
    scheduleProgress,
    ads,
    marking,
    showAds,
    setShowAds,
    waitFrom,
  }: Pick<
    ReturnType<typeof useReaderAds>,
    | "edition"
    | "rawPage"
    | "setPage"
    | "currentPage"
    | "scheduleProgress"
    | "ads"
    | "marking"
    | "showAds"
    | "setShowAds"
    | "waitFrom"
  >,
  stage: RefObject<HTMLDivElement | null>,
) {
  const [direction, setDirection] = useUiPref("reader.direction");
  const [fit, setFit] = useUiPref("reader.fit");
  const [spread, setSpread] = useUiPref("reader.spread");
  const [coverAlone, setCoverAlone] = useUiPref("reader.coverAlone");
  const [animation, setAnimation] = useUiPref("reader.animation");
  const reduceMotion = useSyncExternalStore(subscribeMotion, reducedMotion);
  const [slide, setSlide] = useState<{
    first: number;
    side: "left" | "right";
  }>();
  const [zoom, setZoom] = useState<number>();
  const [rotate, setRotate] = useState(0);
  const [landscapes, setLandscapes] = useState<ReadonlySet<number>>(
    () => new Set(),
  );

  // 横页索引仅在当前版本内有效，切换时在新布局提交前清空。
  const [layoutEdition, setLayoutEdition] = useState(edition);
  if (layoutEdition !== edition) {
    setLayoutEdition(edition);
    setLandscapes(new Set());
  }
  // 子页面在布局阶段读取同一次翻页的起点（双页共用），避免重试沿用旧时间。
  const turnStart = useRef<PerfTimer | undefined>(undefined);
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
  }, [actual, currentPage]);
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
  function goOriginal(raw: number) {
    if (showAds === "false" && ads.has(raw)) {
      setShowAds("true");
      currentPage.current = raw;
      turnStart.current = perfStart();
      setPage(raw);
      scheduleProgress();
    } else go(indexOfPage(raw));
  }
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
    scheduleProgress();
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

  const slideClass =
    animation === "true" && !reduceMotion && slide?.first === screen.first
      ? ` viewer-slide-${slide.side}`
      : "";
  const label = (index: number) => pageLabel(locate(index), count);

  function toggleCover() {
    setSlide(undefined);
    setCoverAlone(coverAlone === "true" ? "false" : "true");
  }
  function toggleAnimation() {
    setSlide(undefined);
    setAnimation(animation === "true" ? "false" : "true");
  }
  return {
    count,
    page,
    actual,
    requestedScreen,
    displayedScreen,
    turnStart,
    pictures,
    firstPage,
    transitioning,
    pageUnavailable,
    blocked,
    goOriginal,
    go,
    move,
    label,
    slideClass,
    rtl,
    setDirection,
    spread,
    spreadMode,
    spreadLabels,
    nextSpread,
    selectSpread,
    toggleSpread,
    toggleCover,
    animation,
    toggleAnimation,
    zoom,
    setZoom,
    changeZoom,
    rotate,
    setRotate,
    fit,
    setFit,
    nextFit,
    cycleFit,
  };
}
