import { writable } from "./media/leave";
import { usePageValue } from "./navigation";
import { IconButton } from "./Icon";
import { cleanWorkTitle } from "../components/cleanTitle";
import { useState } from "react";
import type { Cursor } from "./api";
import { Resource, Title, useMobile } from "./shared";
function group(time: number) {
  const start = new Date();
  start.setHours(0, 0, 0, 0);
  if (time >= start.getTime()) return "今天";
  start.setDate(start.getDate() - 1);
  return time >= start.getTime() ? "昨天" : new Date(time).toLocaleDateString();
}
export function HistoryView({
  detail,
}: {
  detail?: (workId: number) => void;
} = {}) {
  const { api, open, identity, clean } = useMobile();
  const [stack, set] = usePageValue<"cursors", Cursor[]>("cursors", []);
  const [removed, setRemoved] = useState<number[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, report] = useState("");
  async function remove(id: number) {
    if (!writable(api, identity)) return;
    setBusy(true);
    report("");
    try {
      await api.deleteHistory(id);
      setRemoved((prev) => [...prev, id]);
    } catch {
      report("删除历史失败，请重试");
    } finally {
      setBusy(false);
    }
  }
  const cursor = stack.at(-1);
  return (
    <Resource
      key={stack.length}
      load={(signal) =>
        api.listHistory(
          {
            beforeEndedAt: cursor?.endedAt,
            beforeId: cursor?.id,
          },
          signal,
        )
      }
    >
      {({ entries, next }) => {
        const groups = new Map<string, typeof entries>();
        const seen = new Set<number>();
        for (const entry of entries) {
          if (seen.has(entry.workId)) continue;
          seen.add(entry.workId);
          if (removed.includes(entry.sessionId ?? entry.id ?? -1)) continue;
          const label = group(entry.endedAt);
          if (!groups.has(label)) groups.set(label, []);
          groups.get(label)?.push(entry);
        }
        return (
          <>
            {error && <p role="alert">{error}</p>}
            {!groups.size && <p>暂无阅读历史</p>}
            {Array.from(groups, ([label, items]) => (
              <section className="timeline" key={label}>
                <h2 className="historyDayHeading">{label}</h2>
                {items.map((entry) => {
                  const id = entry.sessionId ?? entry.id;
                  const duration =
                    entry.startedAt == null
                      ? null
                      : Math.max(
                          0,
                          Math.round((entry.endedAt - entry.startedAt) / 1000),
                        );
                  return (
                    <div
                      className="moment"
                      data-work-id={entry.workId}
                      key={entry.workId}
                    >
                      <time>
                        {new Date(entry.endedAt).toLocaleTimeString("zh-CN", {
                          hour: "2-digit",
                          minute: "2-digit",
                          hour12: false,
                        })}
                      </time>
                      <article className="line history historyMinimal">
                        <button
                          type="button"
                          className="cover historyCoverBtn"
                          aria-label={
                            (clean
                              ? cleanWorkTitle(entry.title)
                              : entry.title) + " 继续阅读"
                          }
                          disabled={!entry.available}
                          onClick={() =>
                            open({ ...entry, page: entry.endPage })
                          }
                        >
                          <span>暂无封面</span>
                          {entry.available && (
                            <img
                              alt={entry.title + " 的封面"}
                              loading="lazy"
                              decoding="async"
                              src={api.comicCoverUrl(
                                entry.editionId,
                                entry.coverRev,
                              )}
                              onLoad={(e) => {
                                e.currentTarget.hidden = false;
                              }}
                              onError={(e) => {
                                e.currentTarget.hidden = true;
                              }}
                            />
                          )}
                        </button>
                        <div className="historyInfo">
                          <button
                            type="button"
                            className="historyTitleBtn"
                            disabled={!entry.available}
                            onClick={() =>
                              open({ ...entry, page: entry.endPage })
                            }
                          >
                            <h3>
                              <Title text={entry.title} />
                            </h3>
                          </button>
                          <div className="historyMetaRow">
                            <span>
                              第 {entry.endPage + 1}/{entry.pageCount} 页
                              {duration !== null && (
                                <small>
                                  {" "}
                                  · {Math.floor(duration / 60)}分{duration % 60}
                                  秒
                                </small>
                              )}
                            </span>
                            <IconButton
                              icon="详情"
                              className="icon historyDetailBtn"
                              label="查看作品详情"
                              onClick={(e) => {
                                e.stopPropagation();
                                detail?.(entry.workId);
                              }}
                            />
                            {writable(api, identity) && id != null && (
                              <IconButton
                                icon="清空"
                                className="icon danger"
                                label="删除历史"
                                disabled={busy}
                                onClick={() => void remove(id)}
                              />
                            )}
                          </div>
                        </div>
                      </article>
                    </div>
                  );
                })}
              </section>
            ))}
            {cursor && (
              <button onClick={() => set(stack.slice(0, -1))}>上一页</button>
            )}
            {next && (
              <button onClick={() => set([...stack, next])}>下一页</button>
            )}
          </>
        );
      }}
    </Resource>
  );
}
