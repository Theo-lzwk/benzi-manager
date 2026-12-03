import { Icon } from "../../components/Icon";
import type { LibraryQuery, SortKey, StatusFilter } from "../../ipc";

export const sortLabels: Record<SortKey, string> = {
  added: "加入时间",
  title: "标题",
  rating: "评分",
  last_read: "上次阅读",
  page_count: "页数",
  random: "随机",
};

export type LibraryView = "grid" | "list";

export function LibraryToolbar({
  query,
  search,
  setSearch,
  update,
  view,
  setView,
}: {
  query: LibraryQuery;
  search: string;
  setSearch: (text: string) => void;
  update: (fields: Partial<LibraryQuery>) => void;
  view: LibraryView;
  setView: (view: LibraryView) => void;
}) {
  return (
    <div className="library-toolbar" role="group" aria-label="资料库筛选">
      <label className="search-box">
        <Icon name="search" />
        <input
          type="search"
          value={search}
          placeholder="搜索作品标题"
          aria-label="搜索作品"
          onChange={(event) => setSearch(event.target.value)}
        />
      </label>
      <div className="sort-tools">
        <select
          aria-label="排序"
          value={query.sort}
          onChange={(event) => {
            const sort = event.target.value as SortKey;
            update({ sort, randomSeed: sort === "random" ? Date.now() : null });
          }}
        >
          {Object.entries(sortLabels).map(([value, label]) => (
            <option value={value} key={value}>
              {label}
            </option>
          ))}
        </select>
        <button
          type="button"
          className="order-button"
          aria-label={query.descending ? "改为升序" : "改为降序"}
          title={query.descending ? "降序" : "升序"}
          onClick={() => update({ descending: !query.descending })}
        >
          {query.descending ? "↓" : "↑"}
        </button>
      </div>
      <select
        aria-label="评分下限"
        value={query.ratingMin ?? ""}
        onChange={(event) =>
          update({
            ratingMin:
              event.target.value === "" ? null : Number(event.target.value),
          })
        }
      >
        <option value="">评分不限</option>
        {Array.from({ length: 21 }, (_, index) => (
          <option key={index} value={index / 2}>
            {index / 2} 分及以上
          </option>
        ))}
      </select>
      <select
        aria-label="状态筛选"
        value={query.status}
        onChange={(event) =>
          update({ status: event.target.value as StatusFilter })
        }
      >
        <option value="all">全部状态</option>
        <option value="ok">正常</option>
        <option value="missing">失效</option>
      </select>
      <div className="view-switch" role="group" aria-label="视图">
        <button
          type="button"
          aria-label="封面墙"
          title="封面墙"
          aria-pressed={view === "grid"}
          onClick={() => setView("grid")}
        >
          <Icon name="library" />
        </button>
        <button
          type="button"
          aria-label="文字列表"
          title="文字列表"
          aria-pressed={view === "list"}
          onClick={() => setView("list")}
        >
          <Icon name="list" />
        </button>
      </div>
    </div>
  );
}
