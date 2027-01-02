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
    switchMode?: { label: string; fields: Partial<LibraryQuery> };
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
      const include = field === "includeTags";
      const other = include ? "excludeTags" : "includeTags";
      const label = labelFor(
        tags.find((tag) => tag.id === id),
        id,
      );
      const fields = { [field]: query[field].filter((value) => value !== id) };
      conditions.push({
        key: "tag" + id,
        label: (include ? "包含 " : "排除 ") + label,
        fields,
        switchMode: {
          label: label + (include ? "，改为排除" : "，改为包含"),
          fields: { ...fields, [other]: [...query[other], id] },
        },
      });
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

export const clearedConditions: Partial<LibraryQuery> = {
  includeTags: [],
  excludeTags: [],
  seriesId: null,
  rootId: null,
  ratingMin: null,
  ratingMax: null,
  unrated: false,
  formats: [],
  status: "all",
};

export function ActiveFilters({
  actions,
  conditions,
  query,
  update,
  open,
}: {
  actions?: React.ReactNode;
  conditions: ReturnType<typeof activeConditions>;
  query: LibraryQuery;
  update: Update;
  open: () => void;
}) {
  const hasConditions = conditions.length > 0 || !!query.text;
  const clearText = () => update({ text: null });
  return (
    <div
      className="filter-chips active-filters"
      role="group"
      aria-label="当前条件"
    >
      <div
        className="condition-scroll"
        tabIndex={hasConditions ? 0 : undefined}
        role="group"
        aria-label="搜索和筛选条件"
      >
        {conditions.length > 0 && (
          <div className="filter-chips" role="group" aria-label="正在筛选">
            <span className="condition-label">正在筛选</span>
            {conditions.map(({ key, label, fields, switchMode }) => (
              <TagChip
                key={key}
                variant="removable"
                kind="filter"
                title={label}
                label={label}
                actionLabel={switchMode?.label}
                onActivate={switchMode ? () => update(switchMode.fields) : open}
                onRemove={() => update(fields)}
              />
            ))}
          </div>
        )}
        {query.text && (
          <div className="filter-chips" role="group" aria-label="已生效条件">
            <TagChip
              variant="removable"
              kind="search"
              title={"搜索：" + query.text}
              label={"搜索：" + query.text}
              onActivate={clearText}
              onRemove={clearText}
            />
          </div>
        )}
      </div>
      {hasConditions && (
        <button
          type="button"
          className="clear-conditions"
          aria-label="删除全部"
          title="删除全部（仅清空当前搜索和筛选，保留排序）"
          onClick={() =>
            update({
              ...defaultLibraryQuery,
              sort: query.sort,
              descending: query.descending,
              randomSeed: query.randomSeed,
            })
          }
        />
      )}
      {actions}
    </div>
  );
}
