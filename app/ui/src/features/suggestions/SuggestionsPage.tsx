import { useEffect, useEffectEvent, useRef, useState } from "react";
import { usePageState } from "../../state/pageMemory";
import { useTagInputGuard } from "../tags/useTagInputGuard";
import type { PreviewCover } from "../../components/Cover";
import { ConfirmDialog, EmptyState } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import {
  commands,
  coverUrl,
  type SuggestionsFilterArgs,
  type SuggestionsPage as SuggestionsData,
  type SuggestionsSummaryDto,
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
  summaryFailed?: boolean;
  revision: number;
  refresh: () => void;
  openDetail: (workId: WorkId) => void;
  preview?: PreviewCover;
};

export function SuggestionsPage({
  summary,
  summaryFailed,
  revision,
  refresh,
  openDetail,
  preview,
}: Props) {
  const guard = useTagInputGuard();
  const [namespace, setNamespace] = usePageState("suggestionNamespace", null);
  const [highOnly, setHighOnly] = usePageState("suggestionHigh", false);
  const { report } = useFeedback();
  const { busy, run } = useSuggestionAction();
  const [snapshot, setSnapshot] = useState<
    SuggestionsData & SuggestionsFilterArgs & { revision: number }
  >();
  const data =
    snapshot?.namespace === namespace && snapshot.highOnly === highOnly
      ? snapshot
      : undefined;
  const [failed, setFailed] = useState<"append" | "refresh">();
  const [requestType, setRequestType] = useState<
    "refresh" | "append" | undefined
  >("refresh");
  const loading = !!requestType;
  const [confirm, setConfirm] = useState<
    SuggestionsFilterArgs & { count: number; all: boolean; revision: number }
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

  // 刷新中保留旧行供阅读，但不可再用旧编号处理建议。追加分页不使已有行失效。
  const stale =
    data?.revision !== revision ||
    requestType === "refresh" ||
    failed === "refresh";
  const unavailable = busy || stale;
  async function load(append: boolean) {
    if (append && stale) return;
    if (!append) setConfirm(undefined);
    if (append && (pending.current || data?.next == null)) return;
    pending.current?.abort();
    const request = new AbortController();
    pending.current = request;
    setRequestType(append ? "append" : "refresh");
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
        revision,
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
        setRequestType(undefined);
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
    const area =
      scroll.current?.closest(".tag-settings-page") ?? scroll.current;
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
    if (unavailable) return;
    void run(
      () => decideSuggestions(ids, accept),
      ids.length,
      (complete) => {
        if (complete) {
          const removed = new Set(ids);
          setSnapshot((previous) =>
            previous?.revision === revision
              ? {
                  ...previous,
                  works: previous.works
                    .map((work) => ({
                      ...work,
                      items: work.items.filter(({ id }) => !removed.has(id)),
                    }))
                    .filter(({ items }) => items.length > 0),
                }
              : previous,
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
    if (unavailable) return;
    void run(
      () => commands.suggestionsAcceptWhere({ namespace, highOnly }),
      count,
      refresh,
    );
  }

  return (
    <section
      {...guard}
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
          key={revision}
          disabled={unavailable || !summary?.total}
          onClick={() =>
            setConfirm({
              revision,
              namespace: null,
              highOnly: false,
              count: summary?.total ?? 0,
              all: true,
            })
          }
        >
          全部接受{summary && `（${summary.total} 条）`}
        </button>
      </div>
      {summaryFailed && (
        <p role="alert">
          无法读取待确认数量。<button onClick={refresh}>重试统计</button>
        </p>
      )}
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
            <option value="">全部{summary && `（${total}）`}</option>
            {namespaces.map((name) => (
              <option key={name} value={name}>
                {tagNames[name]}
                {summary && `（${countByNamespace.get(name) ?? 0}）`}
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
          key={revision}
          disabled={
            busy ||
            loading ||
            !!failed ||
            data?.revision !== revision ||
            count === 0
          }
          onClick={() =>
            setConfirm({ revision, namespace, highOnly, count, all: false })
          }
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
              key={JSON.stringify([
                workId,
                items.map(({ id, namespace, name }) => [id, namespace, name]),
              ])}
              data-scroll-anchor={"suggestion-" + workId}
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
                  key={"tags" + data.revision}
                  items={items}
                  busy={unavailable}
                  decide={(id, accept) => decide([id], accept)}
                />
                <div
                  className="suggestion-work-actions"
                  key={"group" + data.revision}
                >
                  <button
                    type="button"
                    disabled={unavailable}
                    onClick={() => decide(ids, true)}
                  >
                    全部接受
                  </button>
                  <button
                    type="button"
                    disabled={unavailable}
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
      {failed && !loading && (
        <button type="button" onClick={() => void load(failed === "append")}>
          重试
        </button>
      )}
      {data?.next != null && (
        <div ref={tail}>
          <button
            type="button"
            disabled={stale || loading || !!failed}
            onClick={() => void load(true)}
          >
            加载更多
          </button>
        </div>
      )}
      {confirm && !unavailable && confirm.revision === revision && (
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
