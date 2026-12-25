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
import { type Comic, type Api } from "./api";
import { Route } from "./navigation";
import { useContext } from "react";
import { Resource, useMobile, useBackLayer } from "./shared";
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
  editionId: number;
  start?: number;
  initialRating?: number | null;
  exit: () => void;
};
export function FoldComicReader(props: Props) {
  const { api } = useMobile();
  return (
    <Resource
      key={props.editionId}
      missing={props.exit}
      load={() => api.comicPages(props.editionId)}
    >
      {(comic) =>
        comic.pageCount ? (
          <ReadableComic {...props} comic={comic} />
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
function useProgress(api: Api, comic: Comic, page: number) {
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

  const [warning, warn] = useState("");
  const pending = useRef<(() => void) | undefined>(undefined);
  const latest = useRef<(() => void) | undefined>(undefined);
  useLayoutEffect(() => {
    const body = {
      page,
      pageCount: comic.pageCount,
      clientUpdatedAt: Date.now(),
    };
    const send = () => {
      if (pending.current !== send || (nav && nav.session() !== session))
        return;
      pending.current = undefined;
      api.comicSetProgress(comic.editionId, body, comic.workId).then(
        (result) => {
          if (latest.current === send)
            warn(result.applied ? "" : "电脑端进度更新，未覆盖");
        },
        () => {
          if (latest.current !== send) return;
          warn("进度同步失败");
          pending.current = send;
        },
      );
    };
    latest.current = send;
    pending.current = send;
    const timer = setTimeout(send, 600);
    return () => clearTimeout(timer);
  }, [api, comic, page, nav, session]);
  useEffect(() => {
    const flush = () => pending.current?.();
    const hidden = () => {
      if (document.hidden) flush();
    };
    window.addEventListener("pagehide", flush);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      window.removeEventListener("pagehide", flush);
      document.removeEventListener("visibilitychange", hidden);
      flush();
    };
  }, []);
  return warning;
}
function Reader({
  comic,
  editionId,
  start,
  initialRating,
  exit,
  reveal,
  setReveal,
}: Props & {
  comic: Comic;
  reveal: boolean;
  setReveal: (value: boolean) => void;
}) {
  const {
    api,
    settings: s,
    update,
    clean,
    identity,
    resolvedTheme,
  } = useMobile();
  const dark = (resolvedTheme ?? s.theme) === "dark";
  const [fold, setFold] = useState(getFoldState);
  const [hud, show] = useState(false);
  type Menu = "目录" | "评分" | "设置";
  const [menu, toggle] = useState<Menu>();
  useBackLayer("menu", menu ? () => toggle(undefined) : undefined);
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
  const warning = useProgress(api, comic, anchor);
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
  function jump(p: number) {
    const target = visible.find((i) => i >= p) ?? visible[visible.length - 1];
    go(target);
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
    if (s.volume) return subscribeVolumeKey((d) => turn(d === "down"));
  });
  const fav = favorites.find((f) => f.pageIndex === anchor);
  async function favorite() {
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
        cache={cache}
        landscape={landscape}
        target={target}
        onDecoded={imageDecoded}
        swipe={(right) => {
          if (menu) toggle(undefined);
          else turn(right === s.rtl);
        }}
        tap={(x) => {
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
        index={index}
        onScrollPage={(i) => go(visible[i])}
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
      {menu && (
        <button
          className="dismiss"
          aria-label="关闭菜单"
          onClick={() => toggle(undefined)}
        />
      )}
      {hud && (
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
                  disabled={ratingBusy || identity?.role === "reader"}
                  onChange={saveRating}
                />
                <IconButton
                  icon="重置"
                  label="重置评分"
                  disabled={
                    ratingBusy ||
                    identity?.role === "reader" ||
                    workRating === null
                  }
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
                disabled={busy}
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
function Canvas({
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
  index,
  onScrollPage,
}: {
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
    <div className={strip ? "canvas strip" : "canvas"} {...handlers}>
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
          onScroll={(e) => {
            if (!strip) return;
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
