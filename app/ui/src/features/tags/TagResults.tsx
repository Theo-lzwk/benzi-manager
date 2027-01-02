import {
  Fragment,
  useEffect,
  useEffectEvent,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  commands,
  type TagNamespace,
  type TagUsageDto,
  type TagCandidate,
} from "../../ipc";
import { tagRuleError } from "./tagRuleErrors";
import { usePageState } from "../../state/pageMemory";
import { Icon } from "../../components/Icon";
import { useFeedback } from "../../state/feedback";
import { NamespaceSelect } from "./NamespaceSelect";

const limit = 50;

export function TagPages({
  picker = false,
  namespace,
  query,
  exclude,
  render,
  expandedRow,
}: {
  picker?: boolean;
  namespace: TagNamespace | null;
  query: string | null;
  exclude?: number;
  render: (row: TagUsageDto, candidate?: TagCandidate) => ReactNode;
  expandedRow?: (candidate: TagCandidate) => ReactNode;
}) {
  const { report } = useFeedback();
  const pageId = useId();
  const management = !picker && exclude === undefined;
  const [page, setPage] = useState<{
    items: { usage: TagUsageDto; candidate?: TagCandidate }[];
    next: number | null;
  }>();
  const [loading, setLoading] = useState(true);
  const [failed, setFailed] = useState(false);
  const request = useRef<AbortController>(null);
  const tail = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const resume = useRef<number | undefined>(undefined);

  // 键盘翻页后原按钮会被禁用或移除。只在焦点没有移去别处时接到新行或重试。
  useLayoutEffect(() => {
    if (loading || resume.current === undefined) return;
    const index = resume.current;
    resume.current = undefined;
    const active = document.activeElement;
    if (active && active !== document.body && !tail.current?.contains(active))
      return;
    const first = list.current?.children[index]?.querySelector("button");
    (first ?? tail.current?.querySelector("button"))?.focus();
  }, [loading, failed, page]);

  async function load(cursor: number | null, trigger?: HTMLButtonElement) {
    if (request.current) return;
    if (picker && trigger === document.activeElement)
      resume.current = page?.items.length ?? 0;
    const current = new AbortController();
    request.current = current;
    setLoading(true);
    setFailed(false);
    try {
      const args = { namespace, query, cursor, limit };
      // 只有管理主表需要原词和本次选择凭据，合并和别名选择仍走原分页。
      const result = management
        ? await commands.tagsCandidates(args).then(({ items, next }) => ({
            items: items.map((candidate) => ({
              usage: candidate.usage,
              candidate,
            })),
            next,
          }))
        : await commands.tagsUsage(args).then(({ items, next }) => ({
            items: items.map((usage) => ({ usage })),
            next,
          }));
      if (!current.signal.aborted)
        setPage((prior) =>
          cursor === null
            ? result
            : {
                items: [...(prior?.items ?? []), ...result.items],
                next: result.next,
              },
        );
    } catch (error) {
      if (!current.signal.aborted) {
        report(tagRuleError(error));
        setFailed(true);
      }
    } finally {
      if (request.current === current) {
        request.current = null;
        setLoading(false);
      }
    }
  }

  const firstPage = useEffectEvent(() => void load(null));
  useEffect(() => {
    let active = true;
    queueMicrotask(() => {
      if (active) firstPage();
    });
    return () => {
      active = false;
      request.current?.abort();
      request.current = null;
    };
  }, []);

  const loadMore = useEffectEvent(() => {
    if (!failed && page?.next != null) void load(page.next);
  });
  const cursor = page?.next;
  useEffect(() => {
    if (
      picker ||
      loading ||
      failed ||
      cursor == null ||
      !tail.current ||
      typeof IntersectionObserver === "undefined"
    )
      return;
    const observer = new IntersectionObserver((entries) => {
      if (entries.some(({ isIntersecting }) => isIntersecting)) loadMore();
    });
    observer.observe(tail.current);
    return () => observer.disconnect();
  }, [cursor, failed, loading, picker]);

  const items =
    page?.items.filter(({ usage }) => usage.tag.id !== exclude) ?? [];
  return (
    <>
      {items.length > 0 &&
        (management ? (
          <table className="tag-table existing-tags" aria-label="已有 Tag">
            <thead>
              <tr>
                <th scope="col">关联作品</th>
                <th scope="col">分类</th>
                <th scope="col">显示名称</th>
                <th scope="col">操作</th>
              </tr>
            </thead>
            <tbody>
              {items.map(({ usage: item, candidate }) => (
                <Fragment key={candidate?.selection.token ?? item.tag.id}>
                  <tr data-scroll-anchor={"tag-" + item.tag.id}>
                    {render(item, candidate)}
                  </tr>
                  {candidate && expandedRow?.(candidate)}
                </Fragment>
              ))}
            </tbody>
          </table>
        ) : (
          <ul
            ref={list}
            className={picker ? "existing-tag-options" : "tag-settings-list"}
          >
            {items.map(({ usage: item }) => (
              <li key={item.tag.id}>{render(item)}</li>
            ))}
          </ul>
        ))}
      {loading && <p role="status">正在加载 Tag…</p>}
      {!loading && !failed && items.length === 0 && cursor == null && (
        <p className="tag-settings-hint">没有符合条件的 Tag</p>
      )}
      {failed ? (
        <div className="tag-results-tail" ref={tail}>
          {(picker || management) && (
            <span>
              {management
                ? "无法继续读取标签，请从首页重新加载。"
                : "读取标签失败"}
            </span>
          )}
          <button
            type="button"
            data-tag-page={pageId}
            onClick={(event) =>
              void load(
                management ? null : (cursor ?? null),
                event.currentTarget,
              )
            }
          >
            重试
          </button>
        </div>
      ) : (
        cursor != null && (
          <div className="tag-results-tail" ref={tail}>
            <button
              type="button"
              disabled={loading}
              data-tag-page={pageId}
              onClick={(event) => void load(cursor, event.currentTarget)}
            >
              <Icon name="arrowDown" />
              加载更多
            </button>
          </div>
        )
      )}
    </>
  );
}

export function TagResults({
  secondary,
  revision = 0,
  initialQuery = "",
  exclude,
  render,
  expandedRow,
}: {
  secondary?: ReactNode;
  revision?: number;
  initialQuery?: string;
  exclude?: number;
  render: (row: TagUsageDto, candidate?: TagCandidate) => ReactNode;
  expandedRow?: (candidate: TagCandidate) => ReactNode;
}) {
  const [namespace, setNamespace] = usePageState(
    "tagNamespace",
    null,
    exclude === undefined,
  );
  const [query, setQuery] = usePageState(
    "tagQuery",
    initialQuery,
    exclude === undefined,
  );
  const id = useId();
  const search =
    exclude === undefined
      ? query.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, "")
      : query.trim();
  return (
    <>
      <div className="tag-settings-filters">
        <NamespaceSelect value={namespace} onChange={setNamespace} />
        <label htmlFor={id}>搜索 Tag</label>
        <input
          id={id}
          placeholder={
            exclude === undefined
              ? "正式标签、模糊关键词、原词或译名"
              : undefined
          }
          type="search"
          value={query}
          onChange={({ currentTarget }) => setQuery(currentTarget.value)}
        />
        {secondary}
      </div>
      <TagPages
        key={JSON.stringify([revision, namespace, search])}
        namespace={namespace}
        query={search || null}
        exclude={exclude}
        render={render}
        expandedRow={expandedRow}
      />
    </>
  );
}
