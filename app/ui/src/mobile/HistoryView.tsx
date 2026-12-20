import { useState } from "react";
import type { Cursor } from "./api";
import { Resource, useMobile } from "./shared";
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
          {entries.map((entry, i) => (
            <article key={i} className="line">
              <div>
                <small>{new Date(entry.endedAt).toLocaleString()}</small>
                <h3>{entry.title}</h3>第 {entry.endPage + 1}/{entry.pageCount}{" "}
                页
              </div>
              <button
                disabled={!entry.available}
                onClick={() => open({ ...entry, page: entry.endPage })}
              >
                {entry.available ? "继续阅读" : "不可用"}
              </button>
            </article>
          ))}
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
