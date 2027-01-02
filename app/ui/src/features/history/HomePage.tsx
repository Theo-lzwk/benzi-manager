import { MoreMenu } from "../../components/ToolbarPopover";
import { useCurrentLibrary } from "../libraries/LibraryMenu";
import { DisplayOptions } from "../library/DisplayOptions";
import { useDensityZoom } from "../../components/CardScale";
import { autoColumns, gridGap } from "../../components/useVirtualWindow";
import { useUiPref } from "../../state/uiPrefs";
import { useTitleLayout } from "../library/useTitleLayout";
import {
  useCallback,
  useLayoutEffect,
  useRef,
  useState,
  useEffect,
} from "react";
import {
  commands,
  type HistoryEntry,
  type HistoryCursor,
  type WorkId,
  type WorkCard,
  type EditionId,
} from "../../ipc";
import { useEditionTrash, WorkMenu } from "../library/WorkMenu";
import type { MenuAnchor } from "../../components/ContextMenu";
import { Tile, QuickRating, type Quick } from "../../components/WorkTile";
import { TILE_WIDTH, TILE_GAP } from "../../components/VirtualGrid";
import { useWorkClicks } from "../../components/useWorkClicks";
import type { PreviewCover } from "../../components/Cover";
import { EmptyState, errorMessage } from "../../components/Feedback";
import type { LibraryStore } from "../../state/libraryStore";
import { useResource } from "../../state/useResource";

type Props = {
  store: LibraryStore;
  preview?: PreviewCover;
  refresh: number;
  showLibrary: () => void;
  onShortcut?: (
    target: "recent" | "high" | "explore" | "series" | "authors" | "tags",
  ) => void;
  showHistory: () => void;
  openPage: (id: WorkId) => void;
  open: (id?: WorkId) => void;
  openViewer: (id: EditionId, title: string) => void;
};

export function HomePage(props: Props) {
  const { titleProps } = useTitleLayout();
  return (
    <section
      className="content-page home-page"
      aria-label="主页"
      {...titleProps}
    >
      <RecentWorks {...props} />
    </section>
  );
}

// 历史倒序分页，每部作品只取最近一次。
async function recentWorks(limit: number, signal: AbortSignal) {
  const recent = new Map<WorkId, HistoryEntry>();
  let before: HistoryCursor | null = null;
  do {
    const page = await commands.historyList({ before, limit: 50 });
    if (signal.aborted) return [];
    for (const entry of [...page.entries].sort(
      (a, b) => b.endedAt - a.endedAt,
    )) {
      if (!recent.has(entry.workId)) recent.set(entry.workId, entry);
      if (recent.size === limit) break;
    }
    before = page.next;
  } while (before && recent.size < limit);
  if (!recent.size) return [];
  const cards = await commands.libraryCards({ ids: [...recent.keys()] });
  const byId = new Map(cards.map((card) => [card.id, card]));
  return [...recent.values()].flatMap((entry) => {
    const card = byId.get(entry.workId);
    return card ? [{ card, entry }] : [];
  });
}

function elapsed(ms: number) {
  const minutes = Math.floor(ms / 60000);
  if (minutes < 1) return "刚刚";
  if (minutes < 60) return minutes + " 分钟前";
  if (minutes < 1440) return Math.floor(minutes / 60) + " 小时前";
  return Math.floor(minutes / 1440) + " 天前";
}

function RecentWorks({
  store,
  preview,
  refresh,
  showHistory,
  showLibrary,
  onShortcut,
  open,
  openPage,
  openViewer,
}: Props) {
  const preset = useCurrentLibrary()?.appearance.preset ?? "doujin";
  const [quick, setQuick] = useState<Quick>();
  const pendingRatings = useRef(new Set<WorkId>());
  const closeQuick = useCallback(() => setQuick(undefined), []);
  const [menu, setMenu] = useState<{ card: WorkCard; anchor: MenuAnchor }>();
  const closeMenu = useCallback(() => setMenu(undefined), []);
  const [section, attach] = useState<HTMLElement | null>(null);
  const [width, setWidth] = useState(0);
  const automatic = width ? autoColumns(width, TILE_WIDTH, TILE_GAP) : 4;
  const density = useDensityZoom(
    section?.closest<HTMLElement>(".home-scroll") ?? section,
    automatic,
  );
  const fixed = density === "auto" ? undefined : Number(density);
  const columns = fixed ?? automatic;
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 60000);
    return () => clearInterval(timer);
  }, []);
  useLayoutEffect(() => {
    if (!section) return;
    const resize = () => setWidth(section.clientWidth);
    resize();
    const observer = new ResizeObserver(resize);
    observer.observe(section);
    return () => observer.disconnect();
  }, [section]);
  const pending = useRef<AbortController | null>(null);
  useEffect(() => () => pending.current?.abort(), [columns, refresh]);
  const load = useCallback(() => {
    pending.current?.abort();
    pending.current = new AbortController();
    return recentWorks(columns * 2, pending.current.signal);
  }, [columns]);
  const {
    value: recent,
    error,
    reload,
  } = useResource(load, refresh, queueMicrotask);
  const trash = useEditionTrash(reload);
  const [hideMissing] = useUiPref("hideMissing");
  const value =
    hideMissing === "true"
      ? recent?.filter(({ card }) => card.status !== "missing")
      : recent;
  const clicks = useWorkClicks({
    open,
    dismiss: () => open(undefined),
    activate: () => {},
    read: (id) => {
      const card = value?.find((item) => item.card.id === id)?.card;
      if (card) openViewer(card.primaryEditionId, card.title);
    },
  });
  return (
    <section ref={attach}>
      {trash.dialog}
      {quick && (
        <QuickRating
          key={quick.card.id}
          quick={quick}
          pending={pendingRatings}
          close={closeQuick}
          saved={() => {
            setQuick((old) => (old === quick ? undefined : old));
            store.invalidate({
              updated: [quick.card.id],
              added: [],
              removed: [],
              reset: false,
            });
            reload();
          }}
        />
      )}
      {menu && (
        <WorkMenu
          trash={trash.request}
          card={menu.card}
          anchor={menu.anchor}
          close={closeMenu}
          open={() => openPage(menu.card.id)}
          read={() => openViewer(menu.card.primaryEditionId, menu.card.title)}
        />
      )}
      {onShortcut && preset !== "manga" && (
        <nav className="home-shortcuts" aria-label="本库快捷入口">
          {preset !== "doujin" && (
            <button
              type="button"
              disabled={!value?.length}
              onClick={() => {
                const first = value?.[0];
                if (first) openViewer(first.entry.editionId, first.card.title);
              }}
            >
              继续阅读
            </button>
          )}
          {preset === "ebook" && (
            <>
              <button type="button" onClick={() => onShortcut("authors")}>
                作者
              </button>
              <button type="button" onClick={() => onShortcut("tags")}>
                分类
              </button>
            </>
          )}
          <button type="button" onClick={() => onShortcut("recent")}>
            最近添加
          </button>
          {preset === "doujin" && (
            <>
              <button type="button" onClick={() => onShortcut("high")}>
                高评分
              </button>
              <button type="button" onClick={() => onShortcut("explore")}>
                探索
              </button>
            </>
          )}
        </nav>
      )}
      <div className="page-heading">
        <h2>最近看过</h2>
        <button className="history-link" type="button" onClick={showHistory}>
          查看全部 ›
        </button>
        <MoreMenu items={[]}>
          <DisplayOptions />
        </MoreMenu>
      </div>
      {error ? (
        <EmptyState title={errorMessage(error)}>
          <button onClick={reload}>重试</button>
        </EmptyState>
      ) : !value ? (
        <p role="status">正在加载阅读历史…</p>
      ) : !value.length ? (
        <EmptyState
          title={recent?.length ? "最近作品已按设置隐藏" : "还没有看过的作品"}
        >
          <button className="primary" onClick={showLibrary}>
            去资料库
          </button>
        </EmptyState>
      ) : (
        <div
          className="recent-grid"
          style={{
            gridTemplateColumns: "repeat(" + columns + ",minmax(0,1fr))",
            gap: gridGap(width, TILE_GAP, fixed),
          }}
        >
          {value.slice(0, columns * 2).map(({ card, entry }) => (
            <div key={card.id} data-scroll-anchor={card.id}>
              <div
                className="cover-tile"
                role="button"
                tabIndex={0}
                aria-label={card.title}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    clicks.open(card.id);
                  }
                }}
                onContextMenu={(event) => {
                  event.preventDefault();
                  clicks.cancel();
                  setMenu({
                    card,
                    anchor: {
                      x: event.clientX,
                      y: event.clientY,
                      trigger: event.currentTarget,
                    },
                  });
                }}
                onClick={(e) => clicks.click(e, card.id)}
                onDoubleClick={(e) => clicks.doubleClick(e, card.id)}
              >
                <Tile
                  actions={{
                    active: quick?.card.id,
                    show: (next) => {
                      if (!pendingRatings.current.has(next.card.id))
                        setQuick((old) =>
                          old?.card.id === next.card.id ? undefined : next,
                        );
                    },
                  }}
                  card={card}
                  store={store}
                  preview={preview}
                />
              </div>
              <p className="muted recent-progress">
                读到 {entry.endPage + 1} / {entry.pageCount} 页 ·{" "}
                {elapsed(now - entry.endedAt)}
              </p>
            </div>
          ))}
        </div>
      )}
      {preset === "manga" && (
        <section className="home-queue" aria-label="推荐队列">
          <h2>推荐队列</h2>
          <span className="muted">暂无推荐</span>
        </section>
      )}
    </section>
  );
}
