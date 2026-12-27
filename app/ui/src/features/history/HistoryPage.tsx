import {
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  useState,
  type RefObject,
} from "react";
import { ContextMenu, type MenuAnchor } from "../../components/ContextMenu";
import type { PreviewCover } from "../../components/Cover";
import { unavailableLabels } from "../../components/displays";
import {
  ConfirmDialog,
  EmptyState,
  errorMessage,
} from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import {
  commands,
  coverUrl,
  toIpcError,
  type EditionId,
  type HistoryEntry,
  type HistoryPage as HistoryPageData,
  type WorkId,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useCardPreference } from "../../components/CardPreferences";
import { useResource } from "../../state/useResource";
import { bindScrollMemory, usePageMemory } from "../../state/pageMemory";
import { historyGroups, readingDuration, readingTime } from "./historyDates";

const limit = 50;
const firstPage = () => commands.historyList({ before: null, limit });

type Actions = {
  openViewer: (editionId: EditionId, title: string) => void;
  openDetail: (workId: WorkId) => void;
  preview?: PreviewCover;
};

export function HistoryPage(actions: Actions) {
  const initial = useResource(firstPage);
  const scroll = useRef<HTMLElement>(null);
  const memory = usePageMemory();
  useLayoutEffect(() => {
    if (memory && scroll.current)
      return bindScrollMemory(memory, scroll.current);
  }, [memory]);
  return (
    <section className="history-page" aria-label="阅读历史" ref={scroll}>
      {initial.value ? (
        <Timeline initial={initial.value} scroll={scroll} {...actions} />
      ) : (
        <>
          <div className="page-heading">
            <h2>阅读历史</h2>
          </div>
          {initial.error ? (
            <EmptyState title={errorMessage(initial.error)}>
              <button type="button" onClick={initial.reload}>
                重试
              </button>
            </EmptyState>
          ) : (
            <p role="status">正在加载阅读历史…</p>
          )}
        </>
      )}
    </section>
  );
}

function Timeline({
  initial,
  scroll,
  openViewer,
  openDetail,
  preview,
}: Actions & {
  initial: HistoryPageData;
  scroll: RefObject<HTMLElement | null>;
}) {
  const { report } = useFeedback();
  const [data, setData] = useState(initial);
  const [menu, setMenu] = useState<{
    entry: HistoryEntry;
    anchor: MenuAnchor;
  }>();
  const [confirm, setConfirm] = useState(false);
  const [editing, setEditing] = useState(false);
  const [loading, setLoading] = useState(false);
  const [failure, setFailure] = useState<string>();
  const request = useRef<Promise<HistoryPageData>>(undefined);
  const editingNow = useRef(false);
  const tail = useRef<HTMLDivElement>(null);

  async function loadNext() {
    if (!data.next || request.current || editingNow.current) return;
    const pending = commands.historyList({ before: data.next, limit });
    request.current = pending;
    setLoading(true);
    setFailure(undefined);
    try {
      const page = await pending;
      if (request.current === pending)
        setData((previous) => ({
          entries: [...previous.entries, ...page.entries],
          next: page.next,
        }));
    } catch (error) {
      if (request.current === pending)
        setFailure(errorMessage(toIpcError(error)));
    } finally {
      if (request.current === pending) {
        request.current = undefined;
        setLoading(false);
      }
    }
  }

  const loadVisible = useEffectEvent(() => {
    if (!failure) void loadNext();
  });

  useEffect(() => {
    const node = tail.current;
    const area = scroll.current;
    if (!data.next || !node || !area) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) loadVisible();
      },
      { root: area },
    );
    observer.observe(node);
    function onScroll() {
      if (area && area.scrollTop + area.clientHeight >= area.scrollHeight - 1)
        loadVisible();
    }
    area.addEventListener("scroll", onScroll);
    return () => {
      observer.disconnect();
      area.removeEventListener("scroll", onScroll);
    };
  }, [data.next, scroll]);

  useEffect(
    () => () => {
      request.current = undefined;
    },
    [],
  );

  async function remove(sessionId: number | null) {
    if (editingNow.current) return;
    editingNow.current = true;
    setEditing(true);
    setConfirm(false);
    try {
      if (sessionId === null) {
        await commands.historyClear();
        request.current = undefined;
        setLoading(false);
        setFailure(undefined);
        setData({ entries: [], next: null });
      } else {
        await commands.historyDelete({ sessionIds: [sessionId] });
        setData((previous) => ({
          ...previous,
          entries: previous.entries.filter(
            (entry) => entry.sessionId !== sessionId,
          ),
        }));
      }
    } catch (error) {
      report(error);
    } finally {
      editingNow.current = false;
      setEditing(false);
    }
  }

  return (
    <>
      <div className="page-heading history-heading">
        <h2>阅读历史</h2>
        <button
          type="button"
          className="danger"
          disabled={editing || (!data.entries.length && !data.next)}
          onClick={() => setConfirm(true)}
        >
          清除全部
        </button>
      </div>
      {!data.entries.length && !data.next && (
        <EmptyState title="还没有阅读记录" />
      )}
      <div className="history-timeline">
        {historyGroups(data.entries).map(({ date, label, entries }) => (
          <section
            className="history-group"
            key={date}
            aria-labelledby={`history-date-${date}`}
          >
            <h3 id={`history-date-${date}`}>{label}</h3>
            <ul>
              {entries.map((entry) => {
                const reason = entry.unavailable ?? null;
                const canRead = entry.available && reason === null;
                return (
                  <li
                    key={entry.sessionId}
                    className="history-row"
                    data-scroll-anchor={entry.sessionId}
                    data-unavailable={!canRead}
                    onKeyDown={(event) => {
                      if (event.key !== "Delete" || event.repeat) return;
                      event.preventDefault();
                      void remove(entry.sessionId);
                    }}
                    onContextMenu={(event) => {
                      event.preventDefault();
                      const trigger =
                        event.currentTarget.querySelector<HTMLButtonElement>(
                          ".history-read",
                        );
                      setMenu({
                        entry,
                        anchor: { x: event.clientX, y: event.clientY, trigger },
                      });
                    }}
                  >
                    <time dateTime={new Date(entry.endedAt).toISOString()}>
                      {readingTime(entry)}
                    </time>
                    <div className="history-entry-text">
                      <button
                        type="button"
                        className="history-read"
                        aria-label={`继续阅读 ${entry.title}`}
                        aria-describedby={`history-session-${entry.sessionId}`}
                        aria-disabled={!canRead || undefined}
                        onClick={() => {
                          if (canRead) openViewer(entry.editionId, entry.title);
                        }}
                      >
                        <HistoryCover entry={entry} preview={preview} />
                        <strong>{entry.title}</strong>
                      </button>
                      <div className="history-meta">
                        <span>
                          第 {entry.endPage + 1} / {entry.pageCount} 页
                        </span>
                        <span id={`history-session-${entry.sessionId}`}>
                          阅读
                          {readingDuration(entry).replace(/^([0-9])/u, " $1")}
                          {reason && <> · {unavailableLabels[reason]}</>}
                        </span>
                        <button
                          type="button"
                          className="icon-action history-detail"
                          aria-label="查看作品详情"
                          title="查看作品详情"
                          onClick={(event) => {
                            event.stopPropagation();
                            openDetail(entry.workId);
                          }}
                        >
                          <Icon name="article" width={14} height={14} />
                        </button>
                        <button
                          className="icon-action danger"
                          aria-label="删除"
                          title="删除"
                          type="button"
                          disabled={editing}
                          onClick={() => void remove(entry.sessionId)}
                        >
                          <Icon name="trash" width={14} height={14} />
                        </button>
                      </div>
                    </div>
                  </li>
                );
              })}
            </ul>
          </section>
        ))}
      </div>
      {data.next && (
        <div className="history-more" ref={tail}>
          {failure && <p role="alert">{failure}</p>}
          {loading ? (
            <p role="status">正在加载更多记录…</p>
          ) : (
            <button
              type="button"
              disabled={editing}
              onClick={() => {
                void loadNext();
              }}
            >
              {failure ? "重试" : "加载更多"}
            </button>
          )}
        </div>
      )}
      {menu && (
        <ContextMenu
          anchor={menu.anchor}
          label="阅读记录操作"
          onClose={() => setMenu(undefined)}
          items={[
            {
              label: "删除这条记录",
              disabledReason: editing ? "正在更新记录" : undefined,
              run: () => {
                void remove(menu.entry.sessionId);
              },
            },
            { label: "作品详情", run: () => openDetail(menu.entry.workId) },
          ]}
        />
      )}
      {confirm && (
        <ConfirmDialog
          title="清除全部阅读历史"
          message="确定删除全部阅读记录吗？阅读进度会保留。"
          action="清除全部"
          onCancel={() => setConfirm(false)}
          onConfirm={() => {
            void remove(null);
          }}
        />
      )}
    </>
  );
}

function HistoryCover({
  entry,
  preview,
}: {
  entry: HistoryEntry;
  preview?: PreviewCover;
}) {
  const fit = useCardPreference("coverFit");
  const rev = entry.coverRev;
  return (
    <span className={`history-cover cover-fit-${fit}`} aria-hidden="true">
      <Icon name="file" />
      {rev && (
        <img
          className="cover-picture"
          key={rev}
          src={
            preview
              ? preview(entry.editionId, rev)
              : coverUrl(entry.editionId, rev)
          }
          alt=""
          loading="lazy"
          decoding="async"
          onError={(event) => {
            event.currentTarget.hidden = true;
          }}
        />
      )}
    </span>
  );
}
