import { LibraryRecovery } from "./MobileLibraries";
import {
  clearDraft,
  restoredDraft,
  registerLeave,
  writable,
} from "./media/leave";
import { PageHeader } from "./MobileParts";
import {
  useMemo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { screenAt, pageLabel, pagesIn } from "../features/viewer/spread";
import { cleanWorkTitle } from "../components/cleanTitle";
import { type Comic, type Api, type Detail } from "./api";
import { Route, readingStart, type ReaderTarget } from "./navigation";
import { useContext } from "react";
import { ReadingTagsPanel, ReadingTagsNotice } from "./ReadingTagsPanel";
import { useReadingTagsSupported } from "./readingTags";
import {
  Context,
  type BackLayer,
  Resource,
  useMobile,
  useBackLayer,
} from "./shared";
import {
  getFoldState,
  subscribeFoldState,
  setImmersive,
  setKeepScreenOn,
  setVolumePageTurn,
  subscribeVolumeKey,
} from "./native";
import { ReaderOptions } from "./MobileSettingsView";
import { IconButton } from "./Icon";
import { MobileRating, useWorkRating } from "./MobileRating";
import { usePagePreloader, useSpreadDecode } from "./usePagePreloader";
import { useGestures } from "./useGestures";

type Props = {
  work?: Detail;
  editionId: number;
  start?: number;
  takeStart?: ReaderTarget["takeStart"];
  initialRating?: number | null;
  exit: () => void;
};
export function FoldComicReader(props: Props) {
  const { api, identity } = useMobile();
  return (
    <Resource
      key={props.editionId}
      recovery={<LibraryRecovery />}
      missing={() => {
        clearDraft(api, "progress");
        props.exit();
      }}
      load={async () => {
        const openedAt = props.takeStart?.();
        const preview =
          openedAt == null ||
          !writable(api, identity) ||
          !!restoredDraft(api)?.progress;
        const comic = await api.comicPages(props.editionId, preview);
        return {
          comic,
          takeStart: preview ? undefined : readingStart(openedAt),
        };
      }}
    >
      {({ comic, takeStart }) =>
        comic.pageCount ? (
          <ReadableComic {...props} comic={comic} takeStart={takeStart} />
        ) : (
          <p>没有可读页面</p>
        )
      }
    </Resource>
  );
}
function ReadableComic(props: Props & { comic: Comic }) {
  const { settings } = useMobile();
  const { comic, start } = props;
  const [reveal, setReveal] = useState(
    () => start != null && comic.adPages.includes(start),
  );
  if (
    settings.hideAds &&
    !reveal &&
    new Set(comic.adPages).size === comic.pageCount
  )
    return (
      <section className="options">
        <p>全部页面均已标为广告，暂无可读页面</p>
        <button onClick={() => setReveal(true)}>临时显示广告页</button>
      </section>
    );
  return <Reader {...props} reveal={reveal} setReveal={setReveal} />;
}
function useProgress(
  api: Api,
  comic: Comic,
  page: number,
  takeStart: Props["takeStart"],
) {
  const route = useContext(Route);
  const nav = route?.nav;
  const session = nav?.session();
  useLayoutEffect(() => {
    if (route?.page.reader) {
      route.nav.remember(route.page, "reader", {
        workId: route.page.reader.workId,
        page,
        editionId: comic.editionId,
      });
    }
  }, [route, page, comic.editionId]);

  // 视觉锚点可能因隐藏广告或版式调整而变化，不能通过它推断用户翻了页。
  const [firstPage] = useState(page);
  const [turn, setTurn] = useState<{ page: number; at: number }>();
  const [warning, warn] = useState("");
  const initial = useRef(restoredDraft(api)?.progress);
  const manual = useRef(false);
  const timestamp = useRef(0);
  const currentPage = useRef(page);
  const { identity } = useMobile();
  const admin = writable(api, identity);
  const latest = useRef<(() => void) | undefined>(undefined);
  const [inFlight] = useState(() => new Set<Promise<void>>());
  useLayoutEffect(() => {
    if (!admin) return;
    const page = turn?.page ?? firstPage;
    currentPage.current = page;
    const restored = turn ? undefined : initial.current;
    manual.current = false;
    latest.current = undefined;
    if (restored) {
      // 重挂不是一次新翻页。先核对新清单，放弃已确认写入或失效的旧页。
      if (
        restored.workId !== comic.workId ||
        restored.editionId !== comic.editionId ||
        restored.page !== page ||
        restored.pageCount !== comic.pageCount ||
        restored.rev !== comic.rev
      )
        return;
      timestamp.current = restored.clientUpdatedAt;
      if (
        !restored.dirty ||
        (comic.currentPage === page &&
          comic.progressUpdatedAt != null &&
          comic.progressUpdatedAt >= timestamp.current)
      )
        return;
      manual.current = true;
      warn("阅读进度未确认，离开时可重试");
    } else {
      const at = turn?.at ?? takeStart?.();
      if (at == null) return;
      timestamp.current = at;
    }
    const body = {
      page,
      pageCount: comic.pageCount,
      clientUpdatedAt: timestamp.current,
    };
    let running = false;
    const send = () => {
      if (
        running ||
        latest.current !== send ||
        !api.canWrite() ||
        !api.isCurrent() ||
        (nav && nav.session() !== session)
      )
        return;
      running = true;
      const job = api
        .comicSetProgress(comic.editionId, body, comic.workId)
        .then(
          (result) => {
            if (latest.current === send) {
              latest.current = undefined;
              warn(result.applied ? "" : "电脑端进度更新，未覆盖");
            }
          },
          () => {
            if (latest.current === send) {
              manual.current = true;
              warn("进度同步失败");
            }
          },
        )
        .finally(() => {
          inFlight.delete(job);
          running = false;
        });
      inFlight.add(job);
    };
    latest.current = send;
    if (restored) return;
    const timer = setTimeout(() => {
      if (!manual.current) send();
    }, 600);
    return () => {
      clearTimeout(timer);
    };
  }, [api, admin, comic, firstPage, turn, takeStart, nav, session, inFlight]);
  useLayoutEffect(() => {
    if (!admin) return;
    const flush = () => {
      if (!manual.current) latest.current?.();
    };
    const hidden = () => {
      if (document.hidden) flush();
    };
    const unregister = registerLeave(api, {
      kind: "阅读进度",
      dirty: () => !!latest.current || !!inFlight.size,
      confirm: () => manual.current && !inFlight.size,
      snapshot: () => ({
        progress: {
          workId: comic.workId,
          editionId: comic.editionId,
          page: currentPage.current,
          pageCount: comic.pageCount,
          rev: comic.rev,
          clientUpdatedAt: timestamp.current,
          dirty: !!latest.current,
        },
      }),
      async save() {
        latest.current?.();
        await Promise.all(inFlight);
        return !latest.current;
      },
      discard() {
        latest.current = undefined;
      },
    });
    window.addEventListener("pagehide", flush);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      unregister();
      // 独立阅读视图也可能直接卸载。已完成、放弃或撤权的请求不会再次发送。
      flush();
      latest.current = undefined;
      window.removeEventListener("pagehide", flush);
      document.removeEventListener("visibilitychange", hidden);
    };
  }, [api, admin, inFlight, comic]);
  return {
    warning,
    recordTurn: (page: number) => {
      if (!admin) return;
      warn("");
      setTurn({ page, at: Date.now() });
    },
  };
}
function Reader({
  work,
  comic,
  editionId,
  start,
  takeStart,
  initialRating,
  exit,
  reveal,
  setReveal,
}: Props & {
  comic: Comic;
  reveal: boolean;
  setReveal: (value: boolean) => void;
}) {
  const mobile = useMobile();
  const { api, settings: s, update, clean, identity, resolvedTheme } = mobile;
  const admin = writable(api, identity);
  const dark = (resolvedTheme ?? s.theme) === "dark";
  const [fold, setFold] = useState(getFoldState);
  const [hud, show] = useState(() => !!restoredDraft(api)?.progress?.dirty);
  type Menu = "目录" | "评分" | "设置" | "标签";
  const [menu, toggle] = useState<Menu>();
  const supported = useReadingTagsSupported();
  const tags = supported && work?.workId === comic.workId ? work : undefined;
  const tagsOpen = menu === "标签" && !!tags;
  if (menu === "标签" && !tags) toggle(undefined);
  // 只消费抽屉自己的返回层，避免点到后方书架、详情仍挂载的菜单。
  const [tagLayers] = useState(() => new Map<BackLayer, Set<() => void>>());
  function closeLayer() {
    const inner = tagsOpen && Array.from(tagLayers.get("drawer") ?? []).at(-1);
    if (inner) inner();
    else toggle(undefined);
  }
  useBackLayer("menu", menu ? closeLayer : undefined);
  const [favorites, setFavorites] = useState(comic.favoritePages);
  const [busy, setBusy] = useState(false);
  const [error, report] = useState("");
  const {
    rating: workRating,
    saving: ratingBusy,
    saveRating,
  } = useWorkRating(api, comic.workId, initialRating, report);
  const [imageFailed, setImageFailed] = useState(false);
  const imageDecoded = useCallback((success: boolean) => {
    setImageFailed(!success);
    if (!success) show(true);
  }, []);
  const [landscapes, mark] = useState(new Set<number>());

  const count = comic.pageCount;
  const [all] = useState(() => Array.from({ length: count }, (_, i) => i));
  const [ads] = useState(() => new Set(comic.adPages));
  const hidden = s.hideAds && !reveal;
  const visible = hidden ? all.filter((i) => !ads.has(i)) : all;
  const [currentPage, go] = useState(
    () =>
      visible.find((i) => i >= (start ?? comic.currentPage ?? 0)) ??
      visible[visible.length - 1],
  );
  // 先映射到连续的可读页序号，跨页计算后还原为服务器的物理页码。
  const anchor =
    visible.find((p) => p >= currentPage) ?? visible[visible.length - 1];
  // 广告重新隐藏时将物理锚点移至相邻可读页，避免下次切换跳回广告。
  if (currentPage !== anchor) go(anchor);
  const index = visible.indexOf(anchor);
  const strip = s.layoutMode === "strip";
  const wide =
    fold.viewportWidthDp >= 600 &&
    fold.viewportWidthDp >= fold.viewportHeightDp * 0.92;
  const double =
    s.layoutMode === "double" ||
    (s.layoutMode === "auto" && fold.posture === "flat" && wide);
  const mapped = new Set(
    [...landscapes].map((p) => visible.indexOf(p)).filter((i) => i >= 0),
  );
  const screen = screenAt(index, visible.length, double, s.coverAlone, mapped);
  const group = pagesIn(screen).map((i) => visible[i]);
  const { warning, recordTurn } = useProgress(api, comic, anchor, takeStart);
  const url = useCallback(
    (p: number) => api.comicPageUrl(editionId, p, comic.rev, s.quality),
    [api, editionId, comic.rev, s.quality],
  );
  const cache = usePagePreloader(
    visible
      .slice(Math.max(0, screen.first - 2), screen.last + 6)
      .filter((p) => p != null)
      .map(url),
  );
  useEffect(() => subscribeFoldState(setFold), []);
  useEffect(() => {
    setImmersive(true);
    return () => {
      setImmersive(false);
      setKeepScreenOn(false);
      setVolumePageTurn(false);
    };
  }, []);
  useEffect(() => {
    setKeepScreenOn(s.keep);
  }, [s.keep]);
  useEffect(() => {
    setVolumePageTurn(s.volume);
  }, [s.volume]);
  const roll = useRef<HTMLDivElement>(null);
  // 只在用户滚动期间跟踪长图页码，排除自动定位、方向变化和图片重排。
  const scrolling = useRef(false);
  useLayoutEffect(() => {
    scrolling.current = false;
  }, [fold, s, hidden, tagsOpen]);
  function moveTo(target: number) {
    if (tagsOpen || target === anchor) return;
    recordTurn(target);
    go(target);
  }
  function jump(p: number) {
    const target = visible.find((i) => i >= p) ?? visible[visible.length - 1];
    scrolling.current = false;
    moveTo(target);
    if (strip)
      roll.current?.children[visible.indexOf(target)]?.scrollIntoView({
        block: "start",
      });
  }
  function turn(forward: boolean) {
    const next = visible[forward ? screen.last + 1 : screen.first - 1];
    if (next !== undefined) jump(next);
  }
  useEffect(() => {
    if (s.volume && !tagsOpen)
      return subscribeVolumeKey((d) => turn(d === "down"));
  });
  const fav = favorites.find((f) => f.pageIndex === anchor);
  async function favorite() {
    if (!writable(api, identity) || busy) return;
    setBusy(true);
    report("");
    try {
      if (fav) {
        await api.comicRemoveFavorite(fav.id);
        setFavorites(favorites.filter((f) => f !== fav));
      } else {
        const added = await api.comicAddFavorite(editionId, anchor);
        setFavorites([...favorites, added]);
      }
    } catch {
      report("收藏同步失败");
    } finally {
      setBusy(false);
    }
  }
  const landscape = useCallback(
    (page: number) =>
      mark((prev) => (prev.has(page) ? prev : new Set(prev).add(page))),
    [],
  );
  const [first, second] = s.rtl ? group.reverse() : group;
  const target = useMemo(
    () =>
      strip
        ? undefined
        : [first, second]
            .filter((page) => page != null)
            .map((page) => ({ page, url: url(page) })),
    [strip, first, second, url],
  );
  return (
    <div
      className="reader"
      data-background={s.background}
      data-fit={s.fillHeight ? "height" : "contain"}
      style={{ "--benzi-hinge-gap": fold.hingeWidthPx + "px" } as CSSProperties}
    >
      <Canvas
        blocked={tagsOpen}
        cache={cache}
        landscape={landscape}
        target={target}
        onDecoded={imageDecoded}
        swipe={(right) => {
          if (tagsOpen) return;
          if (menu) toggle(undefined);
          else turn(right === s.rtl);
        }}
        tap={(x) => {
          if (tagsOpen) return;
          if (menu) {
            toggle(undefined);
            return;
          }
          if (x < 0.3) turn(s.rtl);
          else if (x > 0.7) turn(!s.rtl);
          else show((h) => !h);
        }}
        strip={strip}
        hidden={hidden}
        roll={roll}
        scrollingRef={scrolling}
        index={index}
        onScrollPage={(i) => moveTo(visible[i])}
      >
        {strip &&
          visible.map((p) => (
            <img
              draggable={false}
              key={url(p)}
              loading="lazy"
              src={url(p)}
              alt={"第 " + (p + 1) + " 页"}
              onError={() => imageDecoded(false)}
              onLoad={(e) => {
                e.currentTarget.classList.add("loaded");
                if (p === anchor) imageDecoded(true);
                const { naturalWidth: w, naturalHeight: h } = e.currentTarget;
                if (w > h * 1.05) landscape(p);
              }}
            />
          ))}
      </Canvas>
      {tagsOpen && tags && (
        <Context.Provider value={{ ...mobile, backLayers: tagLayers }}>
          <ReaderTagDrawer
            work={tags}
            back={closeLayer}
            close={() => toggle(undefined)}
          />
        </Context.Provider>
      )}
      {tags && !tagsOpen && <ReadingTagsNotice workId={tags.workId} />}
      {menu && !tagsOpen && (
        <button
          className="dismiss"
          aria-label="关闭菜单"
          onClick={() => toggle(undefined)}
        />
      )}
      {hud && !tagsOpen && (
        <>
          <PageHeader
            className="line readerTopBar"
            onClick={() => (menu ? toggle(undefined) : exit())}
          >
            <strong>{clean ? cleanWorkTitle(comic.title) : comic.title}</strong>
          </PageHeader>
          <footer className="readerBottomBar">
            {menu === "目录" && (
              <div className="options readerDirectory" key="目录">
                <div className="preview">
                  {visible.map((p, i) => (
                    <button
                      key={p}
                      aria-current={p === anchor ? "page" : undefined}
                      onClick={() => {
                        jump(p);
                        toggle(undefined);
                      }}
                    >
                      <img
                        alt=""
                        loading="lazy"
                        src={api.comicThumbUrl(editionId, p, comic.rev, 192)}
                      />
                      {i + 1}
                    </button>
                  ))}
                </div>
              </div>
            )}
            {menu === "评分" && (
              <div className="options quickRatingPopover" key="评分">
                <MobileRating
                  value={workRating}
                  hideReset
                  disabled={ratingBusy || !admin}
                  onChange={saveRating}
                />
                <IconButton
                  icon="重置"
                  label="重置评分"
                  disabled={ratingBusy || !admin || workRating === null}
                  onClick={() => void saveRating(null)}
                />
              </div>
            )}
            <div className="line readerPager">
              <IconButton
                icon={s.rtl ? "右" : "左"}
                label="上一屏"
                onClick={() => turn(false)}
              />
              <span>{pageLabel(screen, visible.length)}</span>
              <IconButton
                icon={s.rtl ? "左" : "右"}
                label="下一屏"
                onClick={() => turn(true)}
              />
            </div>
            <input
              aria-label="页码"
              type="range"
              dir={s.rtl ? "rtl" : "ltr"}
              min={0}
              max={visible.length - 1}
              value={index}
              onChange={(e) => jump(visible[Number(e.target.value)])}
            />
            <div className="readerQuickBar">
              <IconButton
                icon="目录"
                aria-expanded={menu === "目录"}
                onClick={() => toggle(menu === "目录" ? undefined : "目录")}
              />
              <IconButton
                icon="收藏"
                className="icon readerFavBtn"
                label={fav ? "取消收藏" : "收藏"}
                disabled={!admin || busy}
                aria-pressed={!!fav}
                onClick={favorite}
              />
              <IconButton
                icon="评分"
                className="icon readerRateBtn"
                label="作品评分"
                aria-pressed={workRating != null}
                aria-expanded={menu === "评分"}
                onClick={() => toggle(menu === "评分" ? undefined : "评分")}
              />
              {tags && (
                <IconButton
                  icon="标签"
                  aria-haspopup="dialog"
                  onClick={() => toggle("标签")}
                />
              )}
              <IconButton
                icon={dark ? "背景浅" : "背景"}
                label={dark ? "切换白底背景" : "切换黑底背景"}
                onClick={() =>
                  update({
                    theme: dark ? "light" : "dark",
                    background: dark ? "white" : "black",
                  })
                }
              />
              <IconButton
                icon="设置"
                aria-expanded={menu === "设置"}
                onClick={() => toggle(menu === "设置" ? undefined : "设置")}
              />
            </div>
            {imageFailed ? "图片加载失败，请切换画质重试" : error || warning}
          </footer>
          {menu === "设置" && (
            <div
              className="readerSettingsBackdrop"
              onClick={(e) => {
                if (e.target === e.currentTarget) toggle(undefined);
              }}
            >
              <section
                role="dialog"
                aria-modal="true"
                aria-label="阅读设置"
                className="options readerSettingsModal"
              >
                <div className="readerSettingsHeader">
                  <h3>阅读设置</h3>
                  <IconButton
                    icon="关闭"
                    label="关闭阅读设置"
                    onClick={() => toggle(undefined)}
                  />
                </div>
                <div className="readerSettingsGroup">
                  <h4>阅读</h4>
                  <ReaderOptions
                    compact
                    items={[
                      "layoutMode",
                      "rtl",
                      "coverAlone",
                      "hideAds",
                      "keep",
                      "volume",
                    ]}
                  />
                  {s.hideAds && ads.size > 0 && (
                    <label className="setting">
                      <span>临时显示广告页</span>
                      <input
                        type="checkbox"
                        checked={reveal}
                        onChange={() => setReveal(!reveal)}
                      />
                    </label>
                  )}
                </div>
                <div className="readerSettingsGroup">
                  <h4>显示与画质</h4>
                  <ReaderOptions compact items={["quality", "fillHeight"]} />
                </div>
              </section>
            </div>
          )}
        </>
      )}
    </div>
  );
}
function ReaderTagDrawer({
  work,
  close,
  back,
}: {
  work: Detail;
  close: () => void;
  back: () => void;
}) {
  const drawer = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    drawer.current?.focus({ preventScroll: true });
  }, []);
  return (
    <div
      className="readerTagBackdrop"
      onClick={(e) => {
        if (e.target === e.currentTarget) back();
      }}
    >
      <section
        ref={drawer}
        tabIndex={-1}
        role="dialog"
        aria-modal="true"
        aria-label="阅读标签"
        className="readerTagDrawer"
        onKeyDown={(e) => {
          if (e.key === "Escape" && !e.defaultPrevented) {
            e.preventDefault();
            back();
          }
        }}
      >
        <div className="readerSettingsHeader">
          <h3>阅读标签</h3>
          <IconButton icon="关闭" label="关闭标签面板" onClick={close} />
        </div>
        <div className="readerTagBody">
          <ReadingTagsPanel work={work} />
        </div>
      </section>
    </div>
  );
}

function Canvas({
  blocked,
  cache,
  landscape,
  target,
  onDecoded,
  swipe,
  tap,
  children,
  strip,
  hidden,
  roll,
  scrollingRef,
  index,
  onScrollPage,
}: {
  blocked: boolean;
  cache: ReturnType<typeof usePagePreloader>;
  landscape: (page: number) => void;
  target?: { page: number; url: string }[];
  onDecoded: (success: boolean) => void;
  swipe: (right: boolean) => void;
  tap: (x: number) => void;
  children: React.ReactNode;
  strip: boolean;
  hidden: boolean;
  roll: React.RefObject<HTMLDivElement | null>;
  scrollingRef: React.RefObject<boolean>;
  index: number;
  onScrollPage: (i: number) => void;
}) {
  const { style, handlers, resetView } = useGestures(tap, swipe);
  const entering = useRef<HTMLDivElement>(null);
  const front = useRef<HTMLDivElement>(null);
  const group = useRef<HTMLImageElement[]>([]);
  // React 管理两个空容器，图片节点由缓存持有。命中时直接移动原节点，
  // 不重新设置 src。重排时与前帧共用的页要留在原处直到整组就绪。
  useLayoutEffect(() => {
    const layer = entering.current;
    if (!target || !layer) return;
    group.current = target.map(({ page, url }) => {
      let img = cache.images.get(url);
      if (!img) {
        img = new Image();
        img.src = url;
        cache.images.set(url, img);
      }
      img.alt = "第 " + (page + 1) + " 页";
      img.draggable = false;
      const check = () => {
        if (img.naturalWidth > img.naturalHeight * 1.05) landscape(page);
      };
      img.onload = check;
      if (img.complete) check();
      return img;
    });
    layer.replaceChildren(
      ...group.current.filter((img) => img.parentNode !== front.current),
    );
    return () => {
      layer.replaceChildren();
      group.current.forEach((img) => {
        img.onload = null;
      });
      group.current = [];
    };
  }, [target, cache, landscape]);
  const ready = useCallback(
    (success: boolean) => {
      const frame = front.current;
      if (success && frame) {
        if (frame.childElementCount) resetView();
        frame.replaceChildren(...group.current);
        frame.classList.toggle("spread", group.current.length === 2);
        frame.classList.add("decoded");
      }
      if (!success) {
        for (const img of group.current) {
          const url = img.getAttribute("src");
          if (url && !cache.decoded.has(url)) cache.images.delete(url);
        }
      }
      onDecoded(success);
    },
    [onDecoded, cache, resetView],
  );
  useSpreadDecode(
    entering,
    target?.map((page) => page.url).join("|") ?? "",
    ready,
    cache.decoded,
  );
  const previousLayout = useRef({ strip: false, hidden });
  useLayoutEffect(() => {
    const previous = previousLayout.current;
    if (strip !== previous.strip) resetView();
    if (strip && (!previous.strip || hidden !== previous.hidden)) {
      roll.current?.children[index]?.scrollIntoView({ block: "start" });
    }
    previousLayout.current = { strip, hidden };
  }, [strip, hidden, roll, index, resetView]);
  return (
    <div
      className={strip ? "canvas strip" : "canvas"}
      inert={blocked}
      {...(blocked ? {} : handlers)}
    >
      {!strip && (
        <>
          <div ref={front} className="pages" style={style} />
          <div ref={entering} className="pages staging" aria-hidden="true" />
        </>
      )}
      {strip && (
        <div
          className="pages"
          ref={roll}
          style={style}
          onWheel={(e) => {
            if (e.deltaY) scrollingRef.current = true;
          }}
          onTouchMove={(e) => {
            scrollingRef.current = e.touches.length === 1;
          }}
          onPointerMove={(e) => {
            if (e.pointerType === "mouse" && e.buttons === 1)
              scrollingRef.current = true;
          }}
          onKeyDown={(e) => {
            if (
              [
                "ArrowUp",
                "ArrowDown",
                "PageUp",
                "PageDown",
                "Home",
                "End",
                " ",
              ].includes(e.key)
            )
              scrollingRef.current = true;
          }}
          onScrollEnd={() => {
            scrollingRef.current = false;
          }}
          onScroll={(e) => {
            if (blocked || !strip || !scrollingRef.current) return;
            const el = e.currentTarget;
            const pos = el.scrollTop + el.clientHeight * 0.35;
            let i = 0;
            while (
              i + 1 < el.children.length &&
              (el.children[i + 1] as HTMLElement).offsetTop <= pos
            )
              i++;
            onScrollPage(i);
          }}
        >
          {children}
        </div>
      )}
    </div>
  );
}
