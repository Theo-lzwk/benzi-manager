import {
  useEffect,
  useEffectEvent,
  useId,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  commands,
  type TagNamespace,
  type TagUsageDto,
  type TagUsagePage,
} from "../../ipc";
import { usePageState } from "../../state/pageMemory";
import { Icon } from "../../components/Icon";
import { useFeedback } from "../../state/feedback";
import { NamespaceSelect } from "./NamespaceSelect";

const limit = 50;

function TagPages({
  namespace,
  query,
  exclude,
  render,
}: {
  namespace: TagNamespace | null;
  query: string | null;
  exclude?: number;
  render: (row: TagUsageDto) => ReactNode;
}) {
  const { report } = useFeedback();
  const [page, setPage] = useState<TagUsagePage>();
  const [loading, setLoading] = useState(true);
  const [failed, setFailed] = useState(false);
  const request = useRef<AbortController>(null);
  const tail = useRef<HTMLDivElement>(null);

  async function load(cursor: number | null) {
    if (request.current) return;
    const current = new AbortController();
    request.current = current;
    setLoading(true);
    setFailed(false);
    try {
      const result = await commands.tagsUsage({
        namespace,
        query,
        cursor,
        limit,
      });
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
        report(error);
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
  }, [cursor, failed, loading]);

  const items = page?.items.filter(({ tag }) => tag.id !== exclude) ?? [];
  return (
    <>
      {items.length > 0 &&
        (exclude === undefined ? (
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
              {items.map((item) => (
                <tr key={item.tag.id} data-scroll-anchor={"tag-" + item.tag.id}>
                  {render(item)}
                </tr>
              ))}
            </tbody>
          </table>
        ) : (
          <ul className="tag-settings-list">
            {items.map((item) => (
              <li key={item.tag.id}>{render(item)}</li>
            ))}
          </ul>
        ))}
      {loading && <p role="status">正在加载 Tag…</p>}
      {!loading && !failed && items.length === 0 && cursor == null && (
        <p className="tag-settings-hint">没有符合条件的 Tag</p>
      )}
      {failed ? (
        <button type="button" onClick={() => void load(cursor ?? null)}>
          重试
        </button>
      ) : (
        cursor != null && (
          <div className="tag-results-tail" ref={tail}>
            <button
              type="button"
              disabled={loading}
              onClick={() => void load(cursor)}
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
  revision = 0,
  initialQuery = "",
  exclude,
  render,
}: {
  revision?: number;
  initialQuery?: string;
  exclude?: number;
  render: (row: TagUsageDto) => ReactNode;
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
  const search = query.trim();
  return (
    <>
      <div className="tag-settings-filters">
        <NamespaceSelect value={namespace} onChange={setNamespace} />
        <label htmlFor={id}>搜索 Tag</label>
        <input
          id={id}
          type="search"
          value={query}
          onChange={({ currentTarget }) => setQuery(currentTarget.value)}
        />
      </div>
      <TagPages
        key={JSON.stringify([revision, namespace, search])}
        namespace={namespace}
        query={search || null}
        exclude={exclude}
        render={render}
      />
    </>
  );
}
