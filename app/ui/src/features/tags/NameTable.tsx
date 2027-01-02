import { Fragment, useLayoutEffect, useMemo, useRef, useState } from "react";
import { usePageState } from "../../state/pageMemory";
import { TagWorkCount } from "./TagWorkCount";
import { Icon } from "../../components/Icon";
import type {
  LocalMapping,
  LocalTerm,
  LocalTermStatus,
  TagDto,
  TagNamespace,
} from "../../ipc";
import {
  displayTagName,
  normalizeTag,
  namespaces,
  tagNames,
} from "../detail/tagNames";
import { categories } from "./ImportRules";

const statuses: Record<LocalTermStatus, string> = {
  known: "已对应",
  mapped: "已修改",
  ambiguous: "待选择",
  pending: "待指定",
  blocked: "已屏蔽",
};
const columns = {
  workCount: "关联作品",
  status: "状态",
  namespace: "分类",
  rawTag: "原名称",
  name: "显示名称",
};
type Column = keyof typeof columns;
const fields = Object.keys(columns) as Column[];
const collate = new Intl.Collator("zh-CN", {
  numeric: true,
  sensitivity: "base",
});

// row.workCount 是原词的历史证据数，只有明确指向的 Tag 能提供书架总数。
function workCount(row: LocalTerm) {
  return row.status === "ambiguous" ? null : (row.target?.workCount ?? 0);
}
function category(row: LocalTerm) {
  return row.namespace ? tagNames[row.namespace] : "待指定";
}
function display(row: LocalTerm, formatted = false) {
  const format = (tag: TagDto) =>
    formatted ? displayTagName(tag.namespace, tag.name) : tag.name;
  if (row.status === "ambiguous") {
    // 沿用原名判重和截断，避免格式化后把不同候选折成一个。
    const unique = new Map<string, TagDto>();
    for (const candidate of row.candidates)
      if (!unique.has(candidate.name)) unique.set(candidate.name, candidate);
    const names = [...unique.values()].map(format);
    if (names.length)
      return names.slice(0, 3).join(" / ") + (names.length > 3 ? " …" : "");
    return row.translation || "待选择";
  }
  if (row.target?.name) return format(row.target);
  if (row.name)
    return formatted ? displayTagName(row.namespace, row.name) : row.name;
  return row.translation || "";
}
function cell(row: LocalTerm, key: Column) {
  switch (key) {
    case "namespace":
      return category(row);
    case "status":
      return statuses[row.status];
    case "name":
      return display(row);
    default:
      return String(row[key]);
  }
}
type EditProps = {
  busy: boolean;
  cancel: () => void;
  change: (source: TagDto, target: Pick<TagDto, "name" | "namespace">) => void;
  map: (entry: LocalMapping) => void;
};

export type NameDraft = {
  rawTag: string;
  sourceId?: number;
  sourceKey: string;
  together: boolean;
  namespace: TagNamespace | null;
  name: string;
};

// 历史只保存输入，不保存预检令牌。原词对照或目标变化后不能继续旧编辑。
function sourceKey(row: LocalTerm, revision: number) {
  return JSON.stringify([
    revision,
    row.status,
    row.namespace,
    row.name,
    row.target?.id,
    row.target?.namespace,
    row.target?.name,
  ]);
}

function sourceTag(row: LocalTerm) {
  return row.status === "ambiguous" || row.status === "pending"
    ? null
    : row.target;
}

function startEdit(row: LocalTerm, revision: number): NameDraft {
  const source = sourceTag(row);
  return {
    rawTag: row.rawTag,
    sourceId: row.target?.id,
    sourceKey: sourceKey(row, revision),
    together: !!source,
    namespace: source?.namespace ?? row.namespace,
    name: row.status === "ambiguous" ? "" : display(row),
  };
}

function InlineName({
  reveal,
  draft,
  edit,
  row,
  shared,
  busy,
  cancel,
  change,
  map,
}: EditProps & {
  reveal: boolean;
  draft: NameDraft;
  edit: (value: NameDraft) => void;
  row: LocalTerm;
  shared: number;
}) {
  const form = useRef<HTMLFormElement>(null);
  useLayoutEffect(() => {
    if (reveal) form.current?.scrollIntoView?.({ block: "nearest" });
  }, [reveal]);
  const source = sourceTag(row);
  const { together, namespace, name } = draft;
  const linked = together && source;
  const allowed = linked ? namespaces : categories.map(([key]) => key);
  const validCategory = allowed.find((key) => key === namespace);
  const disabled =
    busy ||
    !name.trim() ||
    !validCategory ||
    (!!linked && source.namespace === namespace && source.name === name.trim());
  return (
    <form
      ref={form}
      className="name-editor"
      onSubmit={(e) => {
        e.preventDefault();
        if (disabled || !validCategory) return;
        const target = { name: name.trim(), namespace: validCategory };
        if (linked) change(source, target);
        else map({ rawTag: row.rawTag, action: "map", ...target });
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape" && !busy && !e.nativeEvent.isComposing) {
          e.preventDefault();
          e.stopPropagation();
          cancel();
        }
      }}
    >
      {source && (
        <div className="tag-presets">
          <button
            type="button"
            disabled={busy}
            aria-pressed={together}
            onClick={() => edit({ ...draft, together: true })}
          >
            统一改名
          </button>
          <button
            type="button"
            disabled={busy}
            aria-pressed={!together}
            onClick={() => edit({ ...draft, together: false })}
          >
            单独指定对应
          </button>
        </div>
      )}
      {!linked && row.candidates.length > 0 && (
        <div className="name-candidates">
          <span>选择对应或输入自定义名称</span>
          {row.candidates.map((c) => (
            <button
              type="button"
              key={JSON.stringify([c.id, c.namespace, c.name])}
              disabled={busy || !categories.some(([ns]) => ns === c.namespace)}
              aria-pressed={namespace === c.namespace && name === c.name}
              onClick={() => {
                edit({ ...draft, namespace: c.namespace, name: c.name });
              }}
            >
              {tagNames[c.namespace]} · {displayTagName(c.namespace, c.name)}
              {c.id > 0 && "（" + c.workCount + " 部）"}
            </button>
          ))}
        </div>
      )}
      <div className="name-fields">
        <select
          className="tag-category"
          aria-label="目标分类"
          value={validCategory ?? ""}
          disabled={busy}
          onChange={(e) =>
            edit({ ...draft, namespace: e.target.value as TagNamespace })
          }
        >
          {!validCategory && (
            <option value="" disabled>
              请选择分类
            </option>
          )}
          {allowed.map((key) => (
            <option value={key} key={key}>
              {tagNames[key]}
            </option>
          ))}
        </select>
        <input
          autoFocus={reveal}
          aria-label="显示名称"
          required
          disabled={busy}
          placeholder="输入显示名称"
          value={name}
          onChange={(e) => edit({ ...draft, name: e.target.value })}
        />
        <button type="button" disabled={busy} onClick={cancel}>
          取消
        </button>
        <button type="submit" className="primary" disabled={disabled}>
          保存
        </button>
      </div>
      <p className="tag-settings-hint">
        {linked
          ? `将更新 ${source.workCount} 部作品，${shared} 个原名称共用这个 Tag。`
          : `只指定「${row.rawTag}」的后续对应，保留已有作品的 Tag。`}
      </p>
    </form>
  );
}

export type NameView = {
  exact?: boolean;
  query: string;
  status: string;
  ns: string;
  sort: { key: Column; desc: boolean };
  limit: number;
};
const initialView: NameView = {
  query: "",
  status: "",
  ns: "",
  sort: { key: "workCount", desc: true },
  limit: 50,
};

export function NameTable({
  rows,
  onFilterTag,
  blockedOnly,
  direct,
  busy,
  change,
  map,
  act,
  add,
  revision,
  editing,
  setEditing,
}: Pick<EditProps, "busy" | "change" | "map"> & {
  rows: LocalTerm[];
  onFilterTag: (tag: TagDto) => void;
  blockedOnly: boolean;
  direct: Record<"clear" | "block", boolean>;
  revision: number;
  editing?: NameDraft;
  setEditing: (value?: NameDraft) => void;
  act: (terms: LocalTerm[], action: "block" | "clear") => void;
  add: () => void;
}) {
  // 历史只恢复草稿，只有在本次挂载中主动开始编辑才定位、聚焦输入框。
  const [revealEditor, setRevealEditor] = useState(false);
  const editTrigger = useRef<HTMLButtonElement>(null);
  const [view, setView] = usePageState(
    blockedOnly ? "blockedTerms" : "mappedTerms",
    initialView,
  );
  const { query, status, ns, sort, limit } = view;

  function reset(fields: Partial<NameView>) {
    setView({ ...view, ...fields, exact: false, limit: 50 });
    setEditing(undefined);
  }
  const visible = useMemo(() => {
    const q = normalizeTag(query);
    const result = rows.filter(
      (row) =>
        (!view.exact || row.rawTag === query) &&
        (!blockedOnly || row.status === "blocked") &&
        (!status || row.status === status) &&
        (!ns || (row.namespace ?? "unknown") === ns) &&
        (!q ||
          [
            row.rawTag,
            display(row),
            row.translation,
            ...row.candidates.map((c) => c.name),
          ].some((value) => value && normalizeTag(value).includes(q))),
    );
    return result.sort((a, b) => {
      const order =
        sort.key === "workCount"
          ? (workCount(a) ?? -1) - (workCount(b) ?? -1)
          : collate.compare(cell(a, sort.key), cell(b, sort.key));
      return (
        (sort.desc ? -order : order) || collate.compare(a.rawTag, b.rawTag)
      );
    });
  }, [rows, query, blockedOnly, status, ns, sort, view.exact]);
  const onlyBlocked = blockedOnly || status === "blocked";
  const order = sort.desc ? "descending" : "ascending";
  function reorder(key: Column) {
    reset({
      sort: { key, desc: key === sort.key ? !sort.desc : key === "workCount" },
    });
  }
  return (
    <>
      <div className="tag-settings-filters">
        <input
          type="search"
          aria-label="查找原名称或显示名称"
          placeholder="搜原名或显示名"
          value={query}
          disabled={busy}
          onChange={(e) => {
            reset({ query: e.target.value });
          }}
        />
        {!blockedOnly && (
          <select
            className="tag-category"
            aria-label="筛选状态"
            value={status}
            disabled={busy}
            onChange={(e) => {
              reset({ status: e.target.value });
            }}
          >
            <option value="">全部状态</option>
            {Object.entries(statuses).map(([key, value]) => (
              <option value={key} key={key}>
                {value}
              </option>
            ))}
          </select>
        )}
        <select
          className="tag-category"
          aria-label="筛选分类"
          value={ns}
          disabled={busy}
          onChange={(e) => {
            reset({ ns: e.target.value });
          }}
        >
          <option value="">全部分类</option>
          {namespaces.map((n) => (
            <option value={n} key={n}>
              {tagNames[n]}
            </option>
          ))}
          <option value="unknown">待指定</option>
        </select>
        <select
          className="tag-category compact-sort"
          aria-label="排序方式"
          disabled={busy}
          value={sort.key}
          onChange={(e) => reorder(e.target.value as Column)}
        >
          {fields.map((key) => (
            <option key={key} value={key}>
              {columns[key]}
            </option>
          ))}
        </select>
        <button
          className="compact-sort"
          disabled={busy}
          onClick={() => reorder(sort.key)}
        >
          {sort.desc ? "降序" : "升序"}
        </button>
        {!blockedOnly && (
          <button disabled={busy} onClick={add}>
            <Icon name="plus" />
            增加次级 Tag
          </button>
        )}
        {onlyBlocked && visible.length > 1 && (
          <button disabled={busy} onClick={() => act(visible, "clear")}>
            <Icon name="reset" />
            恢复筛选结果（{visible.length}）
          </button>
        )}
      </div>
      {view.exact && (
        <p className="tag-settings-heading tag-settings-hint">
          仅显示对应原词。修改搜索词可查找其他写法。
        </p>
      )}
      <table
        className="tag-table"
        aria-label={blockedOnly ? "已屏蔽的原名称" : "次级 Tag 表"}
      >
        <thead>
          <tr>
            {fields.map((key) => (
              <th
                key={key}
                scope="col"
                aria-sort={sort.key === key ? order : "none"}
              >
                <button onClick={() => reorder(key)} disabled={busy}>
                  {columns[key]}
                  {sort.key === key && (
                    <Icon
                      name={sort.desc ? "arrowDown" : "arrowUp"}
                      width={14}
                      height={14}
                    />
                  )}
                </button>
              </th>
            ))}
            <th scope="col">操作</th>
          </tr>
        </thead>
        <tbody>
          {visible.slice(0, limit).map((row) => {
            const active =
              editing?.rawTag === row.rawTag &&
              editing.sourceKey === sourceKey(row, revision);
            const blocked = row.status === "blocked";
            const toggle = blocked ? "取消屏蔽" : "屏蔽";
            return (
              <Fragment key={row.rawTag}>
                <tr
                  data-scroll-anchor={row.rawTag}
                  className={
                    blocked
                      ? "term-blocked"
                      : active
                        ? "term-selected"
                        : undefined
                  }
                >
                  <td>
                    {workCount(row) === null ? (
                      <span className="muted">待确定</span>
                    ) : (
                      <TagWorkCount
                        tag={row.target}
                        onFilterTag={onFilterTag}
                        disabled={busy}
                      />
                    )}
                  </td>
                  <td>
                    <span className={"term-status " + row.status}>
                      {statuses[row.status]}
                    </span>
                  </td>
                  <td>{category(row)}</td>
                  <td>{row.rawTag}</td>
                  <td>
                    <strong>{display(row, true) || "—"}</strong>
                    {row.status === "mapped" && row.canReset === false && (
                      <small>来源 · 在线对照</small>
                    )}
                    {row.translation &&
                      row.translation !== display(row) &&
                      !(
                        row.status === "ambiguous" &&
                        row.candidates.some((c) => c.name === row.translation)
                      ) && <small>译名 · {row.translation}</small>}
                  </td>
                  <td>
                    <div className="term-actions">
                      {!blocked && (
                        <button
                          disabled={busy}
                          aria-label={"修改次级 Tag " + row.rawTag}
                          title="修改次级 Tag"
                          aria-expanded={active}
                          ref={active ? editTrigger : undefined}
                          onClick={() => {
                            setRevealEditor(!active);
                            setEditing(
                              active ? undefined : startEdit(row, revision),
                            );
                          }}
                        >
                          <Icon name="edit" />
                        </button>
                      )}
                      {row.status === "mapped" && row.canReset !== false && (
                        <button
                          disabled={busy}
                          aria-label={"恢复默认 " + row.rawTag}
                          title="恢复默认次级 Tag 规则"
                          onClick={() => act([row], "clear")}
                        >
                          <Icon name="reset" />
                        </button>
                      )}
                      <button
                        disabled={busy}
                        className={
                          blockedOnly
                            ? "term-restore raw-restore"
                            : blocked
                              ? "term-restore"
                              : "term-block"
                        }
                        data-tag-direct-write={
                          direct[blocked ? "clear" : "block"] || undefined
                        }
                        aria-label={toggle + " " + row.rawTag}
                        title={toggle}
                        onClick={() => act([row], blocked ? "clear" : "block")}
                      >
                        <Icon name={blocked ? "eye" : "block"} />
                        {blockedOnly && toggle}
                      </button>
                    </div>
                  </td>
                </tr>
                {active && !blocked && (
                  <tr className="term-editor">
                    <td colSpan={6}>
                      <InlineName
                        reveal={revealEditor}
                        draft={editing}
                        edit={setEditing}
                        row={row}
                        busy={busy}
                        cancel={() => {
                          setEditing(undefined);
                          editTrigger.current?.focus({ preventScroll: true });
                        }}
                        change={change}
                        map={map}
                        shared={
                          row.target
                            ? rows.filter(
                                (r) => r.target?.id === row.target?.id,
                              ).length
                            : 0
                        }
                      />
                    </td>
                  </tr>
                )}
              </Fragment>
            );
          })}
        </tbody>
      </table>
      <div className="tag-settings-heading">
        <span role="status" className="tag-settings-hint">
          {visible.length
            ? `显示 ${Math.min(limit, visible.length)} / ${visible.length} 个原名称`
            : "没有符合条件的原名称。"}
        </span>
        {visible.length > limit && (
          <button onClick={() => setView({ ...view, limit: limit + 50 })}>
            加载更多
          </button>
        )}
      </div>
    </>
  );
}
