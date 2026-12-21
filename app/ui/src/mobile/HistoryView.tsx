import { useState } from "react";
import type { Cursor } from "./api";
import { Resource, useMobile } from "./shared";
function group(time: number) {
  const start = new Date();
  start.setHours(0, 0, 0, 0);
  if (time >= start.getTime()) return "今天";
  start.setDate(start.getDate() - 1);
  return time >= start.getTime() ? "昨天" : "更早";
}
export function HistoryView() {
  const { api, open } = useMobile();
  const [stack, set] = useState<Cursor[]>([]);
  const cursor = stack.at(-1);
  return (
    <Resource
      key={stack.length}
      load={() =>
        api.listHistory({
          beforeEndedAt: cursor?.endedAt,
          beforeId: cursor?.id,
        })
      }
    >
      {({ entries, next }) => (
        <>
          {!entries.length && <p>暂无阅读历史</p>}
          {["今天", "昨天", "更早"].map((label) => {
            const items = entries
              .filter(
                (entry, i) =>
                  entries.findIndex(
                    (other) => other.workId === entry.workId,
                  ) === i,
              )
              .filter((e) => group(e.endedAt) === label);
            return (
              items.length > 0 && (
                <section key={label}>
                  <h2>{label}</h2>
                  {items.map((entry, i) => (
                    <article
                      key={entry.editionId + "-" + i}
                      className="line history"
                    >
                      <div className="cover">
                        <span>暂无封面</span>
                        {entry.available && (
                          <img
                            alt={entry.title + " 的封面"}
                            loading="lazy"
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
                      </div>
                      <div>
                        <small>
                          {new Date(entry.endedAt).toLocaleString()}
                        </small>
                        <h3>{entry.title}</h3>第 {entry.endPage + 1}/
                        {entry.pageCount} 页
                        <progress
                          max={entry.pageCount}
                          value={entry.endPage + 1}
                        />
                      </div>
                      <button
                        disabled={!entry.available}
                        onClick={() => open({ ...entry, page: entry.endPage })}
                      >
                        {entry.available ? "继续阅读" : "不可用"}
                      </button>
                    </article>
                  ))}
                </section>
              )
            );
          })}
          {cursor && (
            <button onClick={() => set(stack.slice(0, -1))}>上一页</button>
          )}
          {next && (
            <button onClick={() => set([...stack, next])}>下一页</button>
          )}
        </>
      )}
    </Resource>
  );
}
