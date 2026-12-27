import { useEffect, useEffectEvent, useRef, useState } from "react";
import type { PreviewCover } from "../../components/Cover";
import { ConfirmDialog, EmptyState } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import {
  commands,
  coverUrl,
  type SuggestionsFilterArgs,
  type SuggestionsPage as SuggestionsData,
  type SuggestionsSummaryDto,
  type TagNamespace,
  type WorkId,
  type WorkSuggestionsDto,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { namespaces, tagNames } from "../detail/tagNames";
import { SuggestionTags } from "./SuggestionTags";
import { decideSuggestions, useSuggestionAction } from "./suggestionActions";

const limit = 50;

type Props = {
  summary?: SuggestionsSummaryDto;
  revision: number;
  refresh: () => void;
  openDetail: (workId: WorkId) => void;
  preview?: PreviewCover;
};

export function SuggestionsPage({
  summary,
  revision,
  refresh,
  openDetail,
  preview,
}: Props) {
  const [namespace, setNamespace] = useState<TagNamespace | null>(null);
  const [highOnly, setHighOnly] = useState(false);
  const { report } = useFeedback();
  const { busy, run } = useSuggestionAction();
  const [snapshot, setSnapshot] = useState<
    SuggestionsData & SuggestionsFilterArgs
  >();
  const data =
    snapshot?.namespace === namespace && snapshot.highOnly === highOnly
      ? snapshot
      : undefined;
  const [failed, setFailed] = useState<"append" | "refresh">();
  const [loading, setLoading] = useState(true);
  const [confirm, setConfirm] = useState<
    SuggestionsFilterArgs & { count: number; all: boolean }
  >();
  const pending = useRef<AbortController>(null);
  const pages = useRef(0);
  const scroll = useRef<HTMLElement>(null);
  const tail = useRef<HTMLDivElement>(null);
  const countByNamespace = new Map(
    summary?.byNamespace.map((row) => [
      row.namespace,
      highOnly ? row.high : row.count,
    ]),
  );
  const total = highOnly
    ? [...countByNamespace.values()].reduce((sum, n) => sum + n, 0)
    : (summary?.total ?? 0);
  const count =
    namespace === null ? total : (countByNamespace.get(namespace) ?? 0);

  async function load(append: boolean) {
    if (append && (pending.current || data?.next == null)) return;
    pending.current?.abort();
    const request = new AbortController();
    pending.current = request;
    setLoading(true);
    setFailed(undefined);
    const pageCount = append ? 1 : Math.max(1, pages.current);
    let next = append ? (data?.next ?? null) : null;
    const works: WorkSuggestionsDto[] = [];
    let loaded = 0;
    try {
      do {
        const page = await commands.suggestionsList({
          namespace,
          highOnly,
          cursor: next,
          limit,
        });
        if (request.signal.aborted) return;
        works.push(...page.works);
        next = page.next;
        loaded += 1;
      } while (next !== null && loaded < pageCount);
      pages.current = append ? pages.current + loaded : loaded;
      setSnapshot((previous) => ({
        namespace,
        highOnly,
        works: append ? [...(previous?.works ?? []), ...works] : works,
        next,
      }));
    } catch (error) {
      if (!request.signal.aborted) {
        setFailed(append ? "append" : "refresh");
        report(error);
      }
    } finally {
      if (pending.current === request) {
        pending.current = null;
        setLoading(false);
      }
    }
  }

  const reload = useEffectEvent(() => void load(false));
  useEffect(() => {
    pages.current = 0;
    if (scroll.current) scroll.current.scrollTop = 0;
  }, [namespace, highOnly]);
  useEffect(() => {
    let active = true;
    queueMicrotask(() => {
      if (active) reload();
    });
    return () => {
      active = false;
      pending.current?.abort();
      pending.current = null;
    };
  }, [namespace, highOnly, revision]);

  const loadVisible = useEffectEvent(() => {
    if (!failed) void load(true);
  });
  useEffect(() => {
    const node = tail.current;
    const area = scroll.current;
    if (!node || !area || loading) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) loadVisible();
      },
      { root: area },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [data?.next, loading]);

  function decide(ids: number[], accept: boolean) {
    void run(
      () => decideSuggestions(ids, accept),
      ids.length,
      (complete) => {
        if (complete) {
          const removed = new Set(ids);
          setSnapshot(
            (previous) =>
              previous && {
                ...previous,
                works: previous.works
                  .map((work) => ({
                    ...work,
                    items: work.items.filter(({ id }) => !removed.has(id)),
                  }))
                  .filter(({ items }) => items.length > 0),
              },
          );
        }
        refresh();
      },
    );
  }

  function acceptWhere({
    namespace,
    highOnly,
    count,
  }: NonNullable<typeof confirm>) {
    setConfirm(undefined);
    void run(
      () => commands.suggestionsAcceptWhere({ namespace, highOnly }),
      count,
      refresh,
    );
  }

  return (
    <section
      className="suggestions-page"
      aria-label="待确认的 Tag"
      ref={scroll}
      onScroll={({ currentTarget: area }) => {
        if (
          !failed &&
          area.scrollTop + area.clientHeight >= area.scrollHeight - 1
        )
          void load(true);
      }}
    >
      <div className="page-heading">
        <h2>待确认</h2>
        <button
          type="button"
          className="primary"
          disabled={busy || !summary?.total}
          onClick={() =>
            setConfirm({
              namespace: null,
              highOnly: false,
              count: summary?.total ?? 0,
              all: true,
            })
          }
        >
          全部接受（{summary?.total ?? 0} 条）
        </button>
      </div>
      <div className="suggestions-toolbar">
        <label>
          命名空间
          <select
            value={namespace ?? ""}
            disabled={busy}
            onChange={(event) => {
              const value = namespaces.find(
                (name) => name === event.target.value,
              );
              setNamespace(value ?? null);
            }}
          >
            <option value="">全部（{total}）</option>
            {namespaces.map((name) => (
              <option key={name} value={name}>
                {tagNames[name]}（{countByNamespace.get(name) ?? 0}）
              </option>
            ))}
          </select>
        </label>
        <label>
          <input
            type="checkbox"
            checked={highOnly}
            disabled={busy}
            onChange={(event) => setHighOnly(event.target.checked)}
          />
          只看高置信度
        </label>
        <button
          type="button"
          disabled={busy || loading || count === 0}
          onClick={() => setConfirm({ namespace, highOnly, count, all: false })}
        >
          接受当前筛选下的全部
        </button>
      </div>
      {data &&
        data.works.map((work) => {
          const { workId, title, editionId, coverRev, items } = work;
          const ids = items.map(({ id }) => id);
          return (
            <article
              className="suggestion-work"
              key={workId}
              aria-label={title}
            >
              <button
                type="button"
                className="suggestion-cover"
                aria-label={`打开${title}的详情`}
                onClick={() => openDetail(workId)}
              >
                <Icon name="file" />
                {editionId !== null && coverRev !== null && (
                  <img
                    key={`${editionId}:${coverRev}`}
                    src={
                      preview
                        ? preview(editionId, coverRev)
                        : coverUrl(editionId, coverRev)
                    }
                    alt=""
                    loading="lazy"
                    decoding="async"
                    onError={(event) => {
                      event.currentTarget.hidden = true;
                    }}
                  />
                )}
              </button>
              <div className="suggestion-work-details">
                <h3>
                  <button type="button" onClick={() => openDetail(workId)}>
                    {title}
                  </button>
                </h3>
                <SuggestionTags
                  items={items}
                  busy={busy}
                  decide={(id, accept) => decide([id], accept)}
                />
                <div className="suggestion-work-actions">
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => decide(ids, true)}
                  >
                    全部接受
                  </button>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => decide(ids, false)}
                  >
                    全部拒绝
                  </button>
                </div>
              </div>
            </article>
          );
        })}
      {loading && <p role="status">正在加载建议…</p>}
      {!loading && !failed && data?.works.length === 0 && (
        <EmptyState title="没有待确认的 Tag" />
      )}
      {failed && (
        <button type="button" onClick={() => void load(failed === "append")}>
          重试
        </button>
      )}
      {data?.next != null && (
        <div ref={tail}>
          <button
            type="button"
            disabled={loading || !!failed}
            onClick={() => void load(true)}
          >
            加载更多
          </button>
        </div>
      )}
      {confirm !== undefined && (
        <ConfirmDialog
          title={confirm.all ? "接受全部建议" : "接受当前筛选下的全部建议"}
          message={
            confirm.all
              ? `接受全部 ${confirm.count} 条建议？`
              : `将接受 ${confirm.count} 条 Tag 建议。继续吗？`
          }
          action="接受全部"
          onCancel={() => setConfirm(undefined)}
          onConfirm={() => acceptWhere(confirm)}
        />
      )}
    </section>
  );
}
