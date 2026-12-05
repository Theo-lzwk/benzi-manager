import { useEffect, useId, useState, type KeyboardEvent } from "react";
import { formatLabels } from "../../components/displays";
import { ToolbarPopover } from "../../components/ToolbarPopover";
import {
  commands,
  type LibraryFacets,
  type LibraryQuery,
  type RootDto,
  type StatusFilter,
  type TagDto,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { defaultLibraryQuery } from "../../state/uiPrefs";
import { TagCombobox } from "../detail/TagCombobox";
import { normalizeTag, splitTagInput, tagNames } from "../detail/tagNames";
import { RatingFilter } from "./RatingFilter";
import type { LibraryFilters } from "./useLibraryFilters";

const formats = ["folder", "zip", "cbz"] as const;
const statuses = { all: "全部", ok: "正常", missing: "失效" } as const;

type Choice = { id: number; name: string; count?: number };

function SearchableFilter({
  label,
  value,
  selectedName,
  options,
  onChange,
}: {
  label: string;
  value: number | null;
  selectedName?: string;
  options: Choice[];
  onChange: (id: number | null, name?: string) => void;
}) {
  return (
    <ToolbarPopover
      label={label}
      className="facet-picker-trigger"
      trigger={value === null ? "不限" : (selectedName ?? String(value))}
    >
      {(close) => (
        <SearchableOptions
          label={label}
          value={value}
          options={options}
          choose={(choice) => {
            onChange(choice?.id ?? null, choice?.name);
            close();
          }}
        />
      )}
    </ToolbarPopover>
  );
}

function SearchableOptions({
  label,
  value,
  options,
  choose,
}: {
  label: string;
  value: number | null;
  options: Choice[];
  choose: (choice: Choice | null) => void;
}) {
  const [text, setText] = useState("");
  const filtered = options.filter(({ name }) =>
    normalizeTag(name).includes(normalizeTag(text)),
  );
  function move(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    if (event.nativeEvent.isComposing) return;
    const items = Array.from(
      event.currentTarget.querySelectorAll<HTMLElement>("input, button"),
    );
    const current = items.findIndex((item) => item === event.target);
    const next =
      (current + (event.key === "ArrowDown" ? 1 : items.length - 1)) %
      items.length;
    items[next]?.focus();
    event.preventDefault();
  }
  return (
    <div className="facet-picker" onKeyDown={move}>
      <input
        type="search"
        data-popover-focus
        aria-label={"搜索" + label}
        placeholder={"搜索" + label}
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (
            event.key === "Enter" &&
            !event.nativeEvent.isComposing &&
            filtered[0]
          )
            choose(filtered[0]);
        }}
      />
      <div
        className="facet-picker-options"
        role="group"
        aria-label={label + "选项"}
      >
        <button
          type="button"
          aria-pressed={value === null}
          onClick={() => choose(null)}
        >
          不限
        </button>
        {filtered.map((choice) => (
          <button
            type="button"
            key={choice.id}
            aria-pressed={value === choice.id}
            onClick={() => choose(choice)}
          >
            {withCount(choice.name, choice.count)}
          </button>
        ))}
        {!filtered.length && <p className="muted">无匹配选项</p>}
      </div>
    </div>
  );
}

function withCount(label: string, count: number | undefined) {
  return count === undefined ? label : label + " · " + count;
}

function labelFor(tag: TagDto | undefined, id: number) {
  return tag ? tagNames[tag.namespace] + "：" + tag.name : "标签 #" + id;
}

type Update = (fields: Partial<LibraryQuery>) => void;

export function activeConditions(
  query: LibraryQuery,
  tags: TagDto[],
  rootName: string | undefined,
  seriesName: string | undefined,
) {
  const conditions: {
    key: string;
    label: string;
    fields?: Partial<LibraryQuery>;
  }[] = [];
  const add = (key: string, label: string, fields: Partial<LibraryQuery>) =>
    conditions.push({ key, label, fields });
  if (query.text)
    conditions.push({
      key: "text",
      label: "搜索：" + query.text,
    });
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
    add(format, formatLabels[format], {
      formats: query.formats.filter((value) => value !== format),
    });
  }
  if (query.status !== "all")
    add("status", statuses[query.status], { status: "all" });
  if (query.seriesId !== null)
    add("series", "系列：" + (seriesName ?? query.seriesId), {
      seriesId: null,
    });
  if (query.rootId !== null)
    add("root", "根目录：" + (rootName ?? query.rootId), { rootId: null });
  return conditions;
}

export function useLibraryFacets(
  query: LibraryQuery,
  open: boolean,
  refresh: number,
) {
  const [facets, setFacets] = useState<{
    query: LibraryQuery;
    refresh: number;
    value: LibraryFacets;
    allStatuses: number | undefined;
  }>();
  const { report } = useFeedback();
  useEffect(() => {
    if (!open) return;
    let current = true;
    const timer = setTimeout(() => {
      const load = commands.libraryFacets(query);
      const countAllStatuses =
        query.status === "all"
          ? undefined
          : commands.libraryFacets({ ...query, status: "all" }).then(
              ({ total }) => total,
              (error: unknown) => {
                if (current) report(error);
                return undefined;
              },
            );
      void Promise.all([load, countAllStatuses]).then(
        ([value, total]) => {
          if (current)
            setFacets({
              query,
              refresh,
              value,
              // 状态分面只列正常和失效，全部还包括离线和无法读取。
              allStatuses: query.status === "all" ? value.total : total,
            });
        },
        (error: unknown) => {
          if (current) report(error);
        },
      );
    }, 200);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [query, open, refresh, report]);
  return open && facets?.query === query && facets.refresh === refresh
    ? facets
    : undefined;
}

export function FilterBar({
  id,
  query,
  tags,
  roots,
  seriesName,
  facets,
  allStatuses,
  conditions,
  update,
  setTag,
  setSeries,
  clearText,
}: {
  id: string;
  query: LibraryQuery;
  tags: TagDto[];
  roots?: RootDto[];
  seriesName?: string;
  facets?: LibraryFacets;
  allStatuses?: number;
  conditions: ReturnType<typeof activeConditions>;
  update: Update;
  setTag: LibraryFilters["setTag"];
  setSeries: LibraryFilters["setSeries"];
  clearText: () => void;
}) {
  const [text, setText] = useState("");
  const { namespace, prefix } = splitTagInput(text);
  const labelId = useId();
  const knownTags = new Map(tags.map((tag) => [tag.id, tag]));
  const seriesCounts =
    facets?.series.map(({ seriesId, name, count }) => ({
      id: seriesId,
      name,
      count,
    })) ?? [];
  const seriesOptions =
    query.seriesId !== null &&
    seriesName &&
    !seriesCounts.some((item) => item.id === query.seriesId)
      ? [
          { id: query.seriesId, name: seriesName, count: facets?.total },
          ...seriesCounts,
        ]
      : seriesCounts;
  const rootNames = new Map(
    roots?.map(({ id, displayName }) => [id, displayName]),
  );
  const rootCounts = new Map(
    facets?.roots.map(({ rootId, count }) => [rootId, count]),
  );
  const rootOptions = [
    ...new Set([...rootNames.keys(), ...rootCounts.keys()]),
  ].map((id) => ({
    id,
    name: rootNames.get(id) ?? "根目录 #" + id,
    count: facets ? (rootCounts.get(id) ?? 0) : undefined,
  }));
  const statusCounts = new Map(
    facets?.statuses.map(({ status, count }) => [status, count]),
  );
  const [popular, lessPopular] = [
    (facets?.tags ?? []).slice(0, 6),
    (facets?.tags ?? []).slice(6),
  ];
  function pickTag(tag: TagDto) {
    setTag(tag, "include");
    setText("");
  }

  return (
    <section className="filter-bar" id={id} aria-label="筛选条件">
      {conditions.length > 0 && (
        <div className="filter-chips" role="group" aria-label="已生效条件">
          {conditions.map(({ key, label, fields }) => (
            <button
              type="button"
              key={key}
              aria-label={"移除条件 " + label}
              onClick={() => (fields ? update(fields) : clearText())}
            >
              {label} ×
            </button>
          ))}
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
            清除全部
          </button>
        </div>
      )}
      <div className="filter-groups">
        <fieldset>
          <legend>评分</legend>
          <RatingFilter
            value={query.ratingMin}
            counts={facets?.ratings}
            onChange={(ratingMin) =>
              update({
                ratingMin,
                ratingMax:
                  ratingMin !== null &&
                  query.ratingMax !== null &&
                  ratingMin > query.ratingMax
                    ? null
                    : query.ratingMax,
                unrated: false,
              })
            }
          />
          <button
            type="button"
            aria-pressed={query.unrated}
            onClick={() =>
              update({
                unrated: !query.unrated,
                ratingMin: null,
                ratingMax: null,
              })
            }
          >
            {withCount(
              "未评分",
              facets &&
                (facets.ratings.find((item) => item.bucket === null)?.count ??
                  0),
            )}
          </button>
        </fieldset>
        <fieldset>
          <legend>格式</legend>
          {formats.map((format) => (
            <label key={format}>
              <input
                type="checkbox"
                checked={query.formats.includes(format)}
                onChange={(event) =>
                  update({
                    formats: event.target.checked
                      ? [...query.formats, format]
                      : query.formats.filter((value) => value !== format),
                  })
                }
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    event.currentTarget.click();
                  }
                }}
              />
              {withCount(
                formatLabels[format],
                facets &&
                  (facets.formats.find((item) => item.format === format)
                    ?.count ??
                    0),
              )}
            </label>
          ))}
        </fieldset>
        <label className="facet-field">
          状态
          <select
            aria-label="状态筛选"
            value={query.status}
            onChange={(event) =>
              update({ status: event.target.value as StatusFilter })
            }
          >
            <option value="all">{withCount("全部", allStatuses)}</option>
            <option value="ok">
              {withCount("正常", facets && (statusCounts.get("ok") ?? 0))}
            </option>
            <option value="missing">
              {withCount("失效", facets && (statusCounts.get("missing") ?? 0))}
            </option>
          </select>
        </label>
        <div className="facet-field">
          系列
          <SearchableFilter
            label="系列"
            value={query.seriesId}
            selectedName={
              seriesName ??
              seriesOptions.find(({ id }) => id === query.seriesId)?.name
            }
            options={seriesOptions}
            onChange={setSeries}
          />
        </div>
        <div className="facet-field">
          根目录
          <SearchableFilter
            label="根目录"
            value={query.rootId}
            selectedName={
              rootOptions.find(({ id }) => id === query.rootId)?.name
            }
            options={rootOptions}
            onChange={(rootId) => update({ rootId })}
          />
        </div>
      </div>
      <div className="filter-tags" role="group" aria-labelledby={labelId}>
        <span id={labelId}>标签</span>
        <TagCombobox
          label="筛选标签"
          placeholder="查找标签，例如 author:名字"
          value={text}
          onChange={setText}
          lookup={prefix || namespace ? { prefix, namespace } : null}
          onPick={pickTag}
          countFor={(tag) =>
            facets?.tags.find((item) => item.tag.id === tag.id)?.count
          }
        />
        {(["include", "exclude"] as const).flatMap((mode) =>
          (mode === "include" ? query.includeTags : query.excludeTags).map(
            (tagId) => {
              const tag = knownTags.get(tagId);
              const label = labelFor(tag, tagId);
              return (
                <button
                  type="button"
                  key={tagId}
                  aria-label={
                    label + (mode === "include" ? "，改为排除" : "，改为包含")
                  }
                  onClick={() => {
                    if (tag)
                      setTag(tag, mode === "include" ? "exclude" : "include");
                    else if (mode === "include")
                      update({
                        includeTags: query.includeTags.filter(
                          (id) => id !== tagId,
                        ),
                        excludeTags: [...query.excludeTags, tagId],
                      });
                    else
                      update({
                        excludeTags: query.excludeTags.filter(
                          (id) => id !== tagId,
                        ),
                        includeTags: [...query.includeTags, tagId],
                      });
                  }}
                >
                  {mode === "include" ? "包含 " : "排除 "}
                  {label}
                </button>
              );
            },
          ),
        )}
      </div>
      {popular.length > 0 && (
        <div className="popular-tags" role="group" aria-label="常用标签">
          {popular.map(({ tag, count }) => (
            <button
              type="button"
              key={tag.id}
              title={labelFor(tag, tag.id)}
              onClick={() => pickTag(tag)}
            >
              {withCount(tag.name, count)}
            </button>
          ))}
          {lessPopular.length > 0 && (
            <ToolbarPopover label="更多常用标签" trigger="更多">
              {(close) => (
                <div className="facet-picker-options">
                  {lessPopular.map(({ tag, count }, index) => (
                    <button
                      type="button"
                      key={tag.id}
                      data-popover-focus={index === 0 ? true : undefined}
                      title={labelFor(tag, tag.id)}
                      onClick={() => {
                        pickTag(tag);
                        close();
                      }}
                    >
                      {withCount(tag.name, count)}
                    </button>
                  ))}
                </div>
              )}
            </ToolbarPopover>
          )}
        </div>
      )}
    </section>
  );
}
