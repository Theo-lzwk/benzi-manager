import { Cover } from "./MobileParts";
import { useColumns } from "./useColumns";
import { useState, useRef, type ReactNode } from "react";
import { usePageValue } from "./navigation";
import { Resource, useMobile, Title } from "./shared";
import { IconButton } from "./Icon";
import type { Bookmark, FavoriteGroup } from "./api";

type Batch<T> = { items: T[]; total: number };

// 只替换正在载入的尾页。保留已显示的卡片，失败后从同一偏移重试。
export function ProgressiveList<T>({
  initial,
  load,
  children,
}: {
  initial?: Batch<T>;
  load: (offset: number, signal: AbortSignal) => Promise<Batch<T>>;
  children: (items: T[]) => ReactNode;
}) {
  const [previous, setPrevious] = useState<T[]>([]);
  const render = ({ items, total }: Batch<T>) => {
    const all = previous.concat(items);
    return (
      <>
        {children(all)}
        {items.length > 0 && all.length < total && (
          <div className="favPager">
            <button onClick={() => setPrevious(all)}>加载更多</button>
          </div>
        )}
      </>
    );
  };
  if (initial && !previous.length) return render(initial);
  return (
    <Resource
      key={previous.length}
      fallback={
        previous.length ? (
          <>
            {children(previous)}
            <p role="status">载入中…</p>
          </>
        ) : undefined
      }
      load={(signal) => load(previous.length, signal)}
    >
      {render}
    </Resource>
  );
}

function legacyGroups(items: Bookmark[]) {
  const groups = new Map<number, FavoriteGroup>();
  for (const f of items) {
    const group = groups.get(f.workId) ?? {
      workId: f.workId,
      count: 0,
      items: [],
    };
    group.items.push(f);
    group.count++;
    groups.set(f.workId, group);
  }
  return Array.from(groups.values());
}

export function FavoriteTools({
  columns,
  cycleColumns,
  children,
}: Pick<ReturnType<typeof useColumns>, "columns" | "cycleColumns"> & {
  children?: ReactNode;
}) {
  return (
    <div className="favToolbar">
      {children}
      <IconButton
        icon="列数"
        label={`切换列数（当前 ${columns} 列）`}
        onClick={cycleColumns}
      />
    </div>
  );
}

export function FavoriteStatus({ children }: { children: ReactNode }) {
  return (
    <p className="favStatus" role="status">
      {children}
    </p>
  );
}

export function FavoritesView() {
  const { api, open } = useMobile();
  const { columns, cycleColumns, style, pinchRef } = useColumns("favorites");
  const [offset, go] = usePageValue<"offset", number>("offset", 0);
  const limit = 20;
  // 首屏是广告时，封面版本不等于内页版本。仅在加载失败时按版本补取一次只读清单。
  const attempted = useRef(new Set<number>());
  const [revisions, setRevisions] = useState(new Map<number, string>());
  async function recover(editionId: number | null) {
    if (
      !api.isMultiLibrary() ||
      !api.isCurrent() ||
      editionId == null ||
      attempted.current.has(editionId)
    )
      return;
    attempted.current.add(editionId);
    try {
      const { rev } = await api.comicPages(editionId, true);
      if (api.isCurrent())
        setRevisions((prev) => new Map(prev).set(editionId, rev));
    } catch {
      // 保留书签入口，版本不可用时由阅读器给出反馈。
    }
  }
  return (
    <div className="favoritesPinchArea" ref={pinchRef}>
      <Resource
        key={offset}
        loading={
          <>
            <FavoriteTools columns={columns} cycleColumns={cycleColumns} />
            <FavoriteStatus>载入中…</FavoriteStatus>
          </>
        }
        load={(signal) =>
          api.listFavorites({ groupBy: "work", offset, limit }, signal)
        }
      >
        {(page) => {
          const groups = page.groupedByWork
            ? page.groups
            : legacyGroups(page.items);
          const total = page.groupedByWork ? page.workCount : page.total;
          return (
            <>
              <FavoriteTools columns={columns} cycleColumns={cycleColumns}>
                <span className="muted">
                  {page.groupedByWork
                    ? `${page.workCount} 部作品 · ${page.favoriteCount} 个书签`
                    : `${page.total} 个书签`}
                </span>
              </FavoriteTools>
              {!groups.length && <FavoriteStatus>暂无单页收藏</FavoriteStatus>}
              {groups.map((g) => (
                <section
                  className="favGroup"
                  data-work-id={g.workId}
                  key={g.workId}
                >
                  <h2 className="favGroupTitle">
                    <Title text={g.items[0].title} />
                    <small className="muted">
                      {!page.groupedByWork && "本页 "}
                      {g.count} 页
                    </small>
                  </h2>
                  <ProgressiveList
                    initial={{ items: g.items, total: g.count }}
                    load={async (start, signal) => {
                      const result = await api.listFavorites(
                        {
                          groupBy: "work",
                          workId: g.workId,
                          offset: start,
                          limit: 60,
                        },
                        signal,
                      );
                      if (!result.groupedByWork)
                        throw new Error("服务端不支持分组，请刷新");
                      const group = result.groups.find(
                        (item) => item.workId === g.workId,
                      );
                      return {
                        items: group?.items ?? [],
                        total: group?.count ?? 0,
                      };
                    }}
                  >
                    {(items) => (
                      <div className="wall" style={style}>
                        {items.map((f) => (
                          <button
                            className="card"
                            key={f.id}
                            disabled={!f.available || f.editionId == null}
                            onClick={() => {
                              if (f.available && f.editionId != null)
                                open({
                                  ...f,
                                  editionId: f.editionId,
                                  page: f.pageIndex,
                                });
                            }}
                          >
                            <Cover
                              onError={() => void recover(f.editionId)}
                              src={
                                f.available && f.editionId != null
                                  ? api.comicThumbUrl(
                                      f.editionId,
                                      f.pageIndex,
                                      revisions.get(f.editionId) ?? f.coverRev,
                                      256,
                                    )
                                  : undefined
                              }
                              fallback="不可用"
                            >
                              <span className="favPageBadge">
                                第 {f.pageIndex + 1} 页
                              </span>
                            </Cover>
                          </button>
                        ))}
                      </div>
                    )}
                  </ProgressiveList>
                </section>
              ))}
              <div className="favPager">
                {offset > 0 && (
                  <button onClick={() => go(offset - limit)}>上一页</button>
                )}
                {offset + limit < total && (
                  <button onClick={() => go(offset + limit)}>下一页</button>
                )}
              </div>
            </>
          );
        }}
      </Resource>
    </div>
  );
}
