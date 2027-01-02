import { useEffect, useState } from "react";
import {
  commands,
  toIpcError,
  type TagCandidate,
  type TagNamespace,
} from "../../ipc";
import { tagRuleError } from "../tags/tagRuleErrors";
import { matchReason, validChoice } from "./tagAddition";
import { displayTagName, namespaces, tagNames } from "./tagNames";

type Query = {
  namespace: TagNamespace | null;
  query: string | null;
  literal?: string;
  // null 表示取首页，数字是宿主游标，undefined 表示该路已结束。
  cursor?: number | null;
  literalCursor?: number | null;
  // 只随双路续页传递身份，不保留已翻过的选择凭据。
  shown?: ReadonlySet<number>;
};

export type ChoiceItem = { row: TagCandidate; reason: string };
type Page = { items: ChoiceItem[]; next?: Query; raw: boolean };

// 只有已知分类前缀才并查完整写法。分别传回本路游标，不能用另一页的序号换票。
async function candidates(request: Query): Promise<Page> {
  const { namespace, query, literal, cursor, literalCursor } = request;
  const [short, full] = await Promise.all([
    cursor !== undefined
      ? commands.tagsCandidates({ namespace, query, cursor, limit: 40 })
      : undefined,
    literal && literalCursor !== undefined
      ? commands.tagsCandidates({
          namespace: null,
          query: literal,
          cursor: literalCursor,
          limit: 40,
        })
      : undefined,
  ]);
  const seen = new Map<number, ChoiceItem>();
  let raw = false;
  for (const [page, kind] of [
    [short, literal ? "按分类" : ""],
    [full, "完整写法"],
  ] as const) {
    for (const row of page?.items ?? []) {
      if (!validChoice(row)) throw new Error("标签身份无法核实，请重读。");
      const tag = row.usage.tag;
      if (request.shown?.has(tag.id)) continue;
      const previous = seen.get(tag.id);
      const reason = [kind, matchReason(row)].filter(Boolean).join(" · ");
      raw ||= !!row.matchedRawTags.length;
      if (previous) {
        // 同一正式项只显示一次，不替换将提交的凭据。
        if (
          previous.row.selection.name !== tag.name ||
          previous.row.selection.namespace !== tag.namespace
        )
          throw new Error("标签已经变化，请重读。");
        previous.reason += "　" + reason;
      } else seen.set(tag.id, { row, reason });
    }
  }
  const items = Array.from(seen.values()).sort(
    (a, b) =>
      namespaces.indexOf(a.row.selection.namespace) -
      namespaces.indexOf(b.row.selection.namespace),
  );
  const next =
    short?.next != null || full?.next != null
      ? {
          ...request,
          shown: literal
            ? new Set([...(request.shown ?? []), ...seen.keys()])
            : undefined,
          cursor: short?.next ?? undefined,
          literalCursor: full?.next ?? undefined,
        }
      : undefined;
  return { items, next, raw };
}

export function useTagChoices() {
  const [request, load] = useState<Query>();
  const [response, receive] = useState<{
    request: Query;
    page?: Page;
    error?: string;
  }>();
  const [selected, select] = useState<ChoiceItem>();
  const loaded = response?.request === request ? response : undefined;
  const page = loaded?.page;
  const active =
    selected && page?.items.includes(selected) ? selected : undefined;
  function change(next?: Query) {
    select(undefined);
    load(next);
    receive(undefined);
  }
  useEffect(() => {
    if (!request) return;
    let current = true;
    const timer = setTimeout(
      () => {
        void candidates(request).then(
          (page) => {
            if (current) receive({ request, page });
          },
          (error) => {
            if (!current) return;
            const failure = toIpcError(tagRuleError(error));
            receive({
              request,
              error:
                error instanceof Error
                  ? error.message
                  : (failure.code === "conflict" && failure.detail) ||
                    failure.message,
            });
          },
        );
      },
      request.cursor === null ? 180 : 0,
    );
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [request]);
  return { request, page, active, select, change, error: loaded?.error };
}

export function TagChoices({
  choices,
  id,
  pick,
  focus,
}: {
  focus: () => void;
  choices: ReturnType<typeof useTagChoices>;
  id: string;
  pick: (item: ChoiceItem) => void;
}) {
  const { request, page, active, change, error } = choices;
  if (!request) return null;
  const next = page?.next;
  const first = {
    namespace: request.namespace,
    query: request.query,
    literal: request.literal,
    cursor: null,
    literalCursor: request.literal ? null : undefined,
  };
  function pageTo(query: Query) {
    focus();
    change(query);
  }
  if (error)
    return (
      <div className="tag-add-actions">
        <span role="alert">未能读取已有标签。{error}</span>
        <button type="button" onClick={() => pageTo(first)}>
          重试读取标签
        </button>
      </div>
    );
  if (!page)
    return (
      <span role="status" className="muted">
        正在查找已有标签…
      </span>
    );
  return (
    <>
      {request.literal && request.namespace && (
        <small className="muted">
          按{tagNames[request.namespace]}分类查找，同时匹配完整写法「
          {request.literal}」。
        </small>
      )}
      {page.items.length ? (
        <div
          id={id}
          role="listbox"
          aria-label="Tag 名称建议"
          className="tag-add-list"
        >
          {namespaces.map((ns) => {
            const entries = page.items.filter(
              ({ row }) => row.selection.namespace === ns,
            );
            if (!entries.length) return null;
            return (
              <div key={ns} role="group" aria-label={tagNames[ns]}>
                <div className="suggestion-group" aria-hidden="true">
                  {tagNames[ns]}
                </div>
                {entries.map((item) => {
                  const { row, reason } = item;
                  const { tag, works } = row.usage;
                  return (
                    <div
                      key={tag.id}
                      role="option"
                      id={id + "-" + page.items.indexOf(item)}
                      aria-selected={item === active}
                      data-tag-direct-write=""
                      onMouseDown={(e) => e.preventDefault()}
                      onClick={() => pick(item)}
                    >
                      <span>
                        <strong>
                          {displayTagName(tag.namespace, tag.name)}
                        </strong>{" "}
                        · {tagNames[tag.namespace]}
                      </span>
                      <span className="muted">{works} 部</span>
                      {reason && <small className="muted">{reason}</small>}
                    </div>
                  );
                })}
              </div>
            );
          })}
        </div>
      ) : (
        <span className="muted" role="status">
          {request.shown?.size
            ? next
              ? "本页没有新标签，可继续翻页"
              : "已显示全部匹配标签"
            : "没有匹配的已有标签"}
        </span>
      )}
      {page.raw && (
        <small className="muted">
          原词也可查到已屏蔽的写法，手动添加不会解除屏蔽。
        </small>
      )}
      {(next || request.cursor !== null) && (
        <div className="tag-add-actions">
          {request.cursor !== null && (
            <button type="button" onClick={() => pageTo(first)}>
              回到首页
            </button>
          )}
          {next && (
            <button type="button" onClick={() => pageTo(next)}>
              下一页
            </button>
          )}
        </div>
      )}
    </>
  );
}
