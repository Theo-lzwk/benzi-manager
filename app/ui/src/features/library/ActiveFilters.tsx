import { TagChip } from "../../components/TagChip";
import { formatLabels } from "../../components/displays";
import type { LibraryQuery, TagDto } from "../../ipc";
import { defaultLibraryQuery } from "../../state/uiPrefs";
import { tagNames } from "../detail/tagNames";
export const statuses = { all: "全部", ok: "正常", missing: "失效" } as const;

export function labelFor(tag: TagDto | undefined, id: number) {
  return tag ? tagNames[tag.namespace] + "：" + tag.name : "Tag #" + id;
}

export type Update = (fields: Partial<LibraryQuery>) => void;

export function ActiveSearchCondition({
  query,
  clearText,
  update,
}: {
  query: Pick<LibraryQuery, "text" | "sort" | "descending" | "randomSeed">;
  clearText: () => void;
  update: Update;
}) {
  if (!query.text) return null;
  return (
    <div className="filter-chips" role="group" aria-label="已生效条件">
      <TagChip
        variant="removable"
        kind="search"
        title={"搜索：" + query.text}
        label={"搜索：" + query.text}
        onActivate={clearText}
        onRemove={clearText}
      />
      <button
        type="button"
        onClick={() => {
          clearText();
          update({
            ...defaultLibraryQuery,
            sort: query.sort,
            descending: query.descending,
            randomSeed: query.randomSeed,
          });
        }}
      >
        清除搜索和筛选
      </button>
    </div>
  );
}

export function activeConditions(
  query: LibraryQuery,
  tags: TagDto[],
  rootName: string | undefined,
  seriesName: string | undefined,
) {
  const conditions: {
    key: string;
    label: string;
    fields: Partial<LibraryQuery>;
  }[] = [];
  const add = (key: string, label: string, fields: Partial<LibraryQuery>) =>
    conditions.push({ key, label, fields });
  if (query.ratingMin !== null)
    add("min", "评分 ≥ " + query.ratingMin, { ratingMin: null });
  if (query.ratingMax !== null)
    add("max", "评分 ≤ " + query.ratingMax, { ratingMax: null });
  if (query.unrated) add("unrated", "未评分", { unrated: false });
  for (const field of ["includeTags", "excludeTags"] as const) {
    for (const id of query[field]) {
      add(
        field + id,
        (field === "includeTags" ? "包含 " : "排除 ") +
          labelFor(
            tags.find((tag) => tag.id === id),
            id,
          ),
        {
          [field]: query[field].filter((value) => value !== id),
        },
      );
    }
  }
  for (const format of query.formats) {
    add(format, "格式：" + formatLabels[format], {
      formats: query.formats.filter((value) => value !== format),
    });
  }
  if (query.status !== "all")
    add("status", "状态：" + statuses[query.status], { status: "all" });
  if (query.seriesId !== null)
    add("series", "系列：" + (seriesName ?? query.seriesId), {
      seriesId: null,
    });
  if (query.rootId !== null)
    add("root", "根目录：" + (rootName ?? query.rootId), { rootId: null });
  return conditions;
}

export function ActiveFilters({
  actions,
  conditions,
  update,
  open,
}: {
  actions?: React.ReactNode;
  conditions: ReturnType<typeof activeConditions>;
  update: Update;
  open: () => void;
}) {
  if (!conditions.length)
    return actions ? (
      <div className="filter-chips active-filters">{actions}</div>
    ) : null;
  return (
    <div
      className="filter-chips active-filters"
      role="group"
      aria-label="正在筛选"
    >
      正在筛选
      {conditions.map(({ key, label, fields }) => (
        <TagChip
          key={key}
          variant="removable"
          kind="filter"
          title={label}
          label={label.replace(/^包含 /, "")}
          onActivate={open}
          onRemove={() => update(fields)}
        />
      ))}
      <button
        type="button"
        onClick={() =>
          update({
            includeTags: [],
            excludeTags: [],
            seriesId: null,
            rootId: null,
            ratingMin: null,
            ratingMax: null,
            unrated: false,
            formats: [],
            status: "all",
          })
        }
      >
        全部清除
      </button>
      {actions}
    </div>
  );
}
