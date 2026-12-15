import { Icon } from "../../components/Icon";
import {
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import { formatLabels } from "../../components/displays";
import { ToolbarPopover } from "../../components/ToolbarPopover";
import { CountedOption } from "../../components/WorkCount";
import {
  commands,
  type LibraryFacets,
  type LibraryQuery,
  type RootDto,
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
      fitViewport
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
  const selectedIndex = filtered.findIndex(({ id }) => id === value);
  const list = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const container = list.current;
    const selected =
      container?.children[value === null ? 0 : selectedIndex + 1];
    if (!container || !selected || (value !== null && selectedIndex < 0))
      return;
    const keepSelectedVisible = () => {
      const row = selected.getBoundingClientRect();
      const bounds = container.getBoundingClientRect();
      if (row.top < bounds.top) container.scrollTop += row.top - bounds.top;
      else if (row.bottom > bounds.bottom)
        container.scrollTop += row.bottom - bounds.bottom;
    };
    keepSelectedVisible();
    const observer =
      typeof ResizeObserver === "undefined"
        ? undefined
        : new ResizeObserver(keepSelectedVisible);
    observer?.observe(container);
    return () => observer?.disconnect();
  }, [selectedIndex, value]);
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
        ref={list}
        className="facet-picker-options"
        role="group"
        aria-label={label + "选项"}
      >
        <button
          type="button"
          aria-pressed={value === null}
          title="不限"
          onClick={() => choose(null)}
        >
          不限
        </button>
        {filtered.map((choice) => (
          <button
            type="button"
            key={choice.id}
            aria-pressed={value === choice.id}
            title={choice.name}
            onClick={() => choose(choice)}
          >
            <CountedOption
              label={choice.name}
              count={choice.count}
              selected={value === choice.id}
              truncate
            />
          </button>
        ))}
        {!filtered.length && <p className="muted">无匹配选项</p>}
      </div>
    </div>
  );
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

export function useLibraryFacets(
  query: LibraryQuery,
  open: boolean,
  refresh: number,
) {
  const [facets, setFacets] = useState<{
    query: LibraryQuery;
    value: LibraryFacets;
    allStatuses: number | undefined;
  }>();
  const { report } = useFeedback();
  const schedule = useRef<{
    due?: number;
    started?: number;
    requested: number;
    applied: number;
  } | null>(null);
  useLayoutEffect(() => {
    schedule.current = { requested: 0, applied: 0 };
    return () => {
      schedule.current = null;
    };
  }, [query]);

  useLayoutEffect(() => {
    const timing = schedule.current;
    if (!timing) return;
    if (!open) {
      timing.due = undefined;
      timing.started = undefined;
      return;
    }
    const now = performance.now();
    if (timing.started === undefined && timing.due === undefined) {
      timing.due = now + 200;
    }
    const due = timing.due ?? (timing.started ?? now) + 2000;
    const timer = setTimeout(
      () => {
        timing.due = undefined;
        timing.started = performance.now();
        const request = ++timing.requested;
        // 后台事件只重排计时器。同一查询以最新已采用的响应为准。
        const isCurrent = () =>
          schedule.current === timing && request > timing.applied;
        const load = commands.libraryFacets(query);
        const countAllStatuses =
          query.status === "all"
            ? undefined
            : commands.libraryFacets({ ...query, status: "all" }).then(
                ({ total }) => total,
                (error: unknown) => {
                  if (isCurrent()) report(error);
                  return undefined;
                },
              );
        void Promise.all([load, countAllStatuses]).then(
          ([value, total]) => {
            if (!isCurrent()) return;
            timing.applied = request;
            setFacets({
              query,
              value,
              // 状态分面只列正常和失效，全部还包括离线和无法读取。
              allStatuses: query.status === "all" ? value.total : total,
            });
          },
          (error: unknown) => {
            if (isCurrent()) report(error);
          },
        );
      },
      Math.max(0, Math.ceil(due - now)),
    );
    return () => clearTimeout(timer);
  }, [query, open, refresh, report]);
  return open && facets?.query === query ? facets : undefined;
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
        <span key={key}>
          <button type="button" title={label} onClick={open}>
            {label.replace(/^包含 /, "")}
          </button>
          <button
            type="button"
            aria-label={"移除条件 " + label}
            onClick={() => update(fields)}
          >
            <span className="filter-close">
              <Icon name="close" />
            </span>
          </button>
        </span>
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

export function FilterBar({
  id,
  query,
  tags,
  roots,
  seriesName,
  facets,
  allStatuses,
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
      {query.text && (
        <div className="filter-chips" role="group" aria-label="已生效条件">
          <button
            type="button"
            className="filter-search-chip"
            onClick={clearText}
            aria-label={"移除条件 搜索：" + query.text}
          >
            <span>搜索：{query.text}</span>
            <span className="filter-close">
              <Icon name="close" />
            </span>
          </button>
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
            <CountedOption
              label="未评分"
              selected={query.unrated}
              count={
                facets &&
                (facets.ratings.find((item) => item.bucket === null)?.count ??
                  0)
              }
            />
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
              <CountedOption
                label={formatLabels[format]}
                selected={query.formats.includes(format)}
                count={
                  facets &&
                  (facets.formats.find((item) => item.format === format)
                    ?.count ??
                    0)
                }
              />
            </label>
          ))}
        </fieldset>
        <fieldset>
          <legend>状态</legend>
          <div className="status-segments" role="group" aria-label="状态筛选">
            {(["all", "ok", "missing"] as const).map((status) => (
              <button
                type="button"
                key={status}
                aria-pressed={query.status === status}
                onClick={() => update({ status })}
              >
                <CountedOption
                  label={statuses[status]}
                  selected={query.status === status}
                  count={
                    status === "all"
                      ? allStatuses
                      : facets && (statusCounts.get(status) ?? 0)
                  }
                />
              </button>
            ))}
          </div>
        </fieldset>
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
              <CountedOption label={tag.name} count={count} />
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
                      <CountedOption label={tag.name} count={count} />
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
