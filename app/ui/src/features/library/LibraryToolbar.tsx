import {
  BrowseToolbar,
  MultiSelectButton,
  ViewButtons,
} from "../../components/BrowseToolbar";
import { Icon } from "../../components/Icon";
import { MoreMenu, ToolbarPopover } from "../../components/ToolbarPopover";
import type { LibraryQuery, SortKey } from "../../ipc";
import { DisplayOptions } from "./DisplayOptions";
import type { SearchAssist } from "../../ipc";
import { LibrarySearch } from "./LibrarySearch";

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
  selectMode,
  toggleSelectMode,
  query,
  search,
  assist,
  setSearch,
  update,
  view,
  setView,
  filterOpen,
  filterCount,
  filterId,
  toggleFilters,
  onReset,
}: {
  selectMode: boolean;
  toggleSelectMode: () => void;
  query: LibraryQuery;
  search: string;
  assist?: SearchAssist;
  setSearch: (text: string) => void;
  update: (fields: Partial<LibraryQuery>) => void;
  view: LibraryView;
  setView: (view: LibraryView) => void;
  filterOpen: boolean;
  filterCount: number;
  filterId: string;
  toggleFilters: () => void;
  onReset?: () => void;
}) {
  return (
    <BrowseToolbar label="资料库工具栏">
      <LibrarySearch assist={assist} value={search} onChange={setSearch} />
      <MultiSelectButton active={selectMode} toggle={toggleSelectMode} />
      <button
        type="button"
        aria-expanded={filterOpen}
        aria-controls={filterOpen ? filterId : undefined}
        onClick={toggleFilters}
      >
        <Icon name="filterFunnel" />
        筛选
        {filterCount > 0 && <span className="filter-count">{filterCount}</span>}
      </button>
      <div className="sort-tools">
        <ToolbarPopover label="排序" trigger={sortLabels[query.sort]} menu>
          {(close) =>
            (Object.keys(sortLabels) as SortKey[]).map((sort) => (
              <button
                type="button"
                role="menuitemradio"
                aria-checked={query.sort === sort}
                data-popover-focus={query.sort === sort || undefined}
                tabIndex={-1}
                key={sort}
                onClick={() => {
                  update({
                    sort,
                    randomSeed: sort === "random" ? Date.now() : null,
                  });
                  close();
                }}
              >
                {sortLabels[sort]}
              </button>
            ))
          }
        </ToolbarPopover>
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
      <ViewButtons
        list={view === "list"}
        change={(list) => setView(list ? "list" : "grid")}
      />

      <MoreMenu
        items={
          onReset
            ? [{ label: "重置搜索和筛选", icon: "reset", run: onReset }]
            : []
        }
      >
        <DisplayOptions />
      </MoreMenu>
    </BrowseToolbar>
  );
}
