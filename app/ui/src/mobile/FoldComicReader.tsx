import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { screenAt, pageLabel, pagesIn } from "../features/viewer/spread";
import { type Comic, type Api } from "./api";
import { Resource, useMobile } from "./shared";
import {
  getFoldState,
  subscribeFoldState,
  setImmersive,
  setKeepScreenOn,
  setVolumePageTurn,
  subscribeVolumeKey,
} from "./native";
import { ReaderOptions } from "./MobileSettingsView";
import { usePagePreloader } from "./usePagePreloader";
import { useGestures } from "./useGestures";

type Props = { editionId: number; start?: number; exit: () => void };
export function FoldComicReader(props: Props) {
  const { api } = useMobile();
  return (
    <Resource
      key={props.editionId}
      load={() => api.comicPages(props.editionId)}
    >
      {(comic) =>
        comic.pageCount ? (
          <Reader {...props} comic={comic} />
        ) : (
          <p>没有可读页面</p>
        )
      }
    </Resource>
  );
}
function useProgress(api: Api, comic: Comic, page: number) {
  const [warning, warn] = useState("");
  const pending = useRef<(() => void) | undefined>(undefined);
  const latest = useRef<(() => void) | undefined>(undefined);
  useLayoutEffect(() => {
    const body = {
      page,
      pageCount: comic.pageCount,
      clientUpdatedAt: Date.now(),
    };
    try {
      sessionStorage.setItem("comic:" + comic.editionId, String(page));
    } catch {
      /* 禁用存储时仍可阅读 */
    }
    const send = () => {
      if (pending.current !== send) return;
      pending.current = undefined;
      api.comicSetProgress(comic.editionId, body).then(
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
  }, [api, comic, page]);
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
function Reader({ comic, editionId, start, exit }: Props & { comic: Comic }) {
  const { api, settings: s } = useMobile();
  const [fold, setFold] = useState(getFoldState);
  const [hud, show] = useState(true);
  const [options, toggle] = useState(false);
  const [favorites, setFavorites] = useState(comic.favoritePages);
  const [busy, setBusy] = useState(false);
  const [error, report] = useState("");
  const [landscapes, mark] = useState(new Set<number>());
  const [reveal, setReveal] = useState(
    () => start != null && comic.adPages.includes(start),
  );
  const count = comic.pageCount;
  const [all] = useState(() => Array.from({ length: count }, (_, i) => i));
  const [ads] = useState(() => new Set(comic.adPages));
  const hidden = s.hideAds && !reveal && ads.size < count;
  const visible = hidden ? all.filter((i) => !ads.has(i)) : all;
  const [currentPage, go] = useState(
    () =>
      visible.find((i) => i >= (start ?? comic.currentPage ?? 0)) ??
      visible[visible.length - 1],
  );
  // 先映射到连续的可读页序号，跨页计算后还原为服务器的物理页码。
  const anchor = currentPage;
  const index = visible.indexOf(anchor);
  const strip = s.layoutMode === "strip";
  const wide =
    fold.viewportWidthDp >= 600 || fold.viewportWidthDp > fold.viewportHeightDp;
  const double =
    s.layoutMode === "double" ||
    (s.layoutMode === "auto" && fold.posture === "flat" && wide);
  const mapped = new Set(
    [...landscapes].map((p) => visible.indexOf(p)).filter((i) => i >= 0),
  );
  const screen = screenAt(index, visible.length, double, s.coverAlone, mapped);
  const group = pagesIn(screen).map((i) => visible[i]);
  const first = visible[screen.first],
    last = visible[screen.last];
  const warning = useProgress(api, comic, anchor);
  const url = (p: number) =>
    api.comicPageUrl(editionId, p, comic.rev, s.quality);
  usePagePreloader(
    [1, 2, 3, -1]
      .map((d) => visible[(d < 0 ? screen.first : screen.last) + d])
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
  const order = strip ? visible : s.rtl ? group.reverse() : group;
  return (
    <div
      className="reader"
      style={{ "--benzi-hinge-gap": fold.hingeWidthPx + "px" } as CSSProperties}
    >
      <Canvas
        key={strip ? "strip" + hidden : anchor}
        tap={(x) => {
          if (x < 0.3) turn(s.rtl);
          else if (x > 0.7) turn(!s.rtl);
          else show((h) => !h);
        }}
        strip={strip}
        roll={roll}
        index={index}
        onScrollPage={(i) => go(visible[i])}
      >
        {order.map((p) => (
          <img
            draggable={false}
            key={url(p)}
            loading={strip ? "lazy" : "eager"}
            src={url(p)}
            alt={"第 " + (p + 1) + " 页"}
            onError={() => report("图片加载失败，请切换画质重试")}
            onLoad={(e) => {
              e.currentTarget.classList.add("loaded");
              const { naturalWidth: w, naturalHeight: h } = e.currentTarget;
              if (w > h * 1.05)
                mark((prev) => (prev.has(p) ? prev : new Set(prev).add(p)));
            }}
          />
        ))}
      </Canvas>
      {hud && (
        <>
          <header>
            <div className="line">
              <button onClick={exit}>返回</button>
              <strong>{comic.title}</strong>
              <button onClick={() => toggle(!options)}>选项</button>
              <button disabled={busy} aria-pressed={!!fav} onClick={favorite}>
                {fav ? "取消收藏" : "收藏"}
              </button>
            </div>
            {options && (
              <div className="options">
                <ReaderOptions />
              </div>
            )}
          </header>
          <footer>
            <div className="line">
              <button onClick={() => turn(false)}>上一屏</button>
              <span>{pageLabel({ first, last }, count)}</span>
              <button onClick={() => turn(true)}>下一屏</button>
            </div>
            <input
              aria-label="页码"
              type="range"
              dir={s.rtl ? "rtl" : "ltr"}
              min={0}
              max={count - 1}
              value={anchor}
              onChange={(e) => jump(Number(e.target.value))}
            />
            {s.hideAds && comic.adPages.length > 0 && (
              <>
                跳过 {hidden ? comic.adPages.length : 0} 页广告{" "}
                <button
                  onClick={() => {
                    if (reveal && ads.has(anchor) && ads.size < count)
                      go(
                        all.find((p) => p >= anchor && !ads.has(p)) ??
                          all.filter((p) => !ads.has(p)).at(-1)!,
                      );
                    setReveal(!reveal);
                  }}
                >
                  {reveal ? "恢复隐藏" : "临时显示广告页"}
                </button>
              </>
            )}
            {error || warning}
          </footer>
        </>
      )}
    </div>
  );
}
function Canvas({
  tap,
  children,
  strip,
  roll,
  index,
  onScrollPage,
}: {
  tap: (x: number) => void;
  children: React.ReactNode;
  strip: boolean;
  roll: React.RefObject<HTMLDivElement | null>;
  index: number;
  onScrollPage: (i: number) => void;
}) {
  const { style, handlers } = useGestures(tap);
  const [initial] = useState(index);
  useLayoutEffect(() => {
    if (strip)
      roll.current?.children[initial]?.scrollIntoView({ block: "start" });
  }, [strip, roll, initial]);
  return (
    <div className={strip ? "canvas strip" : "canvas"} {...handlers}>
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
    </div>
  );
}
