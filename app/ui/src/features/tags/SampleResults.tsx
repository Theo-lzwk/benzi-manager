import { useEffect, useMemo, useRef, useState } from "react";
import { Modal } from "../../components/Feedback";
import { RuleConfirm, rulePreference } from "./RuleConfirm";
import type { PreviewView } from "./PreviewSession";
import type {
  LocalImportDiscovery,
  LocalImportSelection,
  LocalImportSample,
  LocalImportDiff,
  LocalMapping,
  TagNamespace,
} from "../../ipc";
import { displayTagName, normalizeTag, tagNames } from "../detail/tagNames";
import {
  actionNames,
  Counts,
  reasons,
  WorkDetails,
} from "./LocalImportResults";
import { Category, categoryOf, MappingEditor, rule } from "./LocalMappings";
import { categories } from "./ImportRules";
import { Checking } from "./ImportScope";
import { Icon } from "../../components/Icon";

const categoryAction = "修改分类";

type Entry = LocalImportDiff & {
  variants: LocalImportDiff[];
  n: number;
  actions: Set<string>;
  reasons: Set<string>;
};

// 同一原词有的作品沿用历史关系，有的作品按当前规则写入，优先展示拟写入目标。
function rank(tag: LocalImportDiff) {
  return tag.action === "auto"
    ? 0
    : tag.action === "pending"
      ? 1
      : tag.reason === "previous_mapping"
        ? 3
        : 2;
}
function frequencies(sample: LocalImportSample) {
  const entries = new Map<string, Entry>();
  for (const work of sample.works) {
    const seen = new Set<string>();
    for (const tag of work.tags) {
      const row: Entry = entries.get(tag.rawTag) ?? {
        ...tag,
        n: 0,
        variants: [],
        actions: new Set<string>(),
        reasons: new Set<string>(),
      };
      const index = row.variants.findIndex(
        (v) => v.namespace === tag.namespace && v.name === tag.name,
      );
      if (index < 0) row.variants.push(tag);
      else if (rank(tag) < rank(row.variants[index])) row.variants[index] = tag;
      row.actions.add(tag.action);
      if (tag.reason) row.reasons.add(tag.reason);
      if (!seen.has(tag.rawTag)) row.n++;
      seen.add(tag.rawTag);
      entries.set(tag.rawTag, row);
    }
  }
  return [...entries.values()]
    .map((entry) => {
      const variants = entry.variants.sort(
        (a, b) =>
          rank(a) - rank(b) ||
          a.namespace.localeCompare(b.namespace) ||
          a.name.localeCompare(b.name),
      );
      return { ...entry, ...variants[0] };
    })
    .sort((a, b) => b.n - a.n);
}

export function SampleResults({
  editRules,
  view,
  cancellableBatchIds,
  result,
  selection,
  description,
  busy,
  updating,
  recalculate,
  apply,
  close,
  notice,
}: {
  editRules: () => void;
  view: PreviewView;
  cancellableBatchIds: number[];
  result: LocalImportDiscovery;
  selection: LocalImportSelection;
  description: string;
  busy: boolean;
  updating: string;
  recalculate: (
    excluded: string[],
    changes?: LocalMapping[],
    cancelBatchIds?: number[],
  ) => void;
  apply: (full: boolean) => void;
  close: (view: PreviewView) => void;
  notice: string;
}) {
  const { sample, validWorks, missing, abnormal, skipped, issues } = result;
  const entries = useMemo(() => frequencies(sample), [sample]);
  const [query, setQuery] = useState(view.query);
  const [filter, setFilter] = useState(view.filter);
  const [namespace, setNamespace] = useState<TagNamespace | null>(
    view.namespace,
  );
  const [pending, setPending] = useState<LocalMapping[]>();
  const [editing, setEditing] = useState<LocalMapping>();
  const [details, setDetails] = useState<"异常明细" | "逐部明细">();
  const [limit, setLimit] = useState(view.limit);
  const list = useRef<HTMLDivElement>(null);
  // Modal 在被动 effect 里打开；父组件在其打开后才能恢复真实滚动范围。
  useEffect(() => {
    if (list.current) list.current.scrollTop = view.top;
  }, [view.top]);
  function pause() {
    close({
      query,
      filter,
      namespace,
      limit,
      top: list.current?.scrollTop ?? 0,
    });
  }
  const excluded = useMemo(
    () => new Set(selection.excludedRawTags),
    [selection],
  );
  const visible = useMemo(() => {
    const q = normalizeTag(query);
    return entries.filter((tag) => {
      if (namespace && !tag.variants.some((v) => v.namespace === namespace))
        return false;
      if (
        q &&
        !tag.variants.some((v) =>
          normalizeTag(v.name + " " + tag.rawTag).includes(q),
        )
      )
        return false;
      if (filter === "excluded") return excluded.has(tag.rawTag);
      if (filter === "unknown")
        return (
          !categoryOf(tag.namespace) ||
          tag.reasons.has("ambiguous") ||
          tag.reasons.has("needs_mapping")
        );
      return !filter || tag.actions.has(filter);
    });
  }, [entries, query, filter, namespace, excluded]);
  const selected = visible.filter((tag) => !excluded.has(tag.rawTag));
  const editable = selected.filter((tag) => !tag.actions.has("blocked"));
  const ambiguous = editable.some((tag) => tag.variants.length > 1);
  const blockable = editable.filter((tag) => !tag.actions.has("alias_ignored"));
  function direct(kind: LocalMapping["action"], count = 1, action?: string) {
    return rulePreference(
      selection.libraryUid,
      kind,
      cancellableBatchIds,
      count,
      action,
    ).skip;
  }
  const rowDirect = { block: direct("block"), clear: direct("clear") };
  function reset() {
    setLimit(80);
    list.current?.scrollTo?.(0, 0);
  }
  function toggle(rows: Entry[], include: boolean) {
    const next = new Set(excluded);
    for (const row of rows)
      if (include) next.delete(row.rawTag);
      else next.add(row.rawTag);
    recalculate([...next]);
  }
  function save(changes: LocalMapping[], cancelBatchIds: number[]) {
    setPending(undefined);
    setEditing(undefined);
    recalculate(selection.excludedRawTags, changes, cancelBatchIds);
  }
  const count = sample.works.length;
  const show = visible.slice(0, limit);
  return (
    <Modal title="抽样预览" className="import-preview" onClose={pause}>
      <header>
        <div className="tag-settings-heading">
          <h2>抽样预览 · 已抽取 {count} 部</h2>
          <div className="tag-settings-buttons">
            <button disabled={busy} onClick={editRules}>
              分类规则
            </button>
            <button
              className="icon-button"
              aria-label="关闭预览"
              disabled={busy}
              onClick={pause}
            >
              <Icon name="close" />
            </button>
          </div>
        </div>
        <div className="tag-settings-heading">
          <span className="import-scope-label" title={description}>
            {description}
          </span>
          <span>
            共 {sample.total} 部 · 有效 {validWorks} · 缺失 {missing} · 异常{" "}
            {abnormal} · 未检查 {skipped}
          </span>
          <div className="tag-settings-buttons">
            <button
              onClick={() => setDetails("异常明细")}
              disabled={!issues.length || busy}
            >
              异常明细
            </button>
            <button
              onClick={() => setDetails("逐部明细")}
              disabled={!count || busy}
            >
              逐部明细
            </button>
          </div>
        </div>
      </header>
      {entries.length ? (
        <div className="import-body" ref={list}>
          <div className="import-tools">
            <div className="tag-settings-filters">
              <input
                type="search"
                value={query}
                aria-label="筛选原词"
                placeholder="搜索中文名或原词"
                onChange={(e) => {
                  setQuery(e.currentTarget.value);
                  reset();
                }}
              />
              <Category
                value={namespace}
                change={(v) => {
                  setNamespace(v);
                  reset();
                }}
                placeholder="全部分类"
              />
              <select
                aria-label="筛选处理方式"
                value={filter}
                onChange={(e) => {
                  setFilter(e.currentTarget.value);
                  reset();
                }}
              >
                <option value="">全部状态</option>
                <option value="unknown">待指定</option>
                {[
                  "pending",
                  "auto",
                  "excluded",
                  "existing",
                  "blocked",
                  "alias_ignored",
                  "rejected",
                  "skipped",
                  "suggested",
                  "conflict",
                ].map((a) => (
                  <option key={a} value={a}>
                    {actionNames[a]}
                  </option>
                ))}
              </select>
            </div>
            <div className="tag-settings-buttons">
              <strong>
                <Icon name="multiSelect" /> 本次包含 {selected.length} /{" "}
                {visible.length} 词
              </strong>
              <button
                disabled={busy || selected.length === visible.length}
                onClick={() => toggle(visible, true)}
              >
                全部勾选
              </button>
              <button
                disabled={busy || !selected.length}
                onClick={() => toggle(visible, false)}
              >
                取消勾选
              </button>
              <button
                className="import-block"
                data-tag-direct-write={
                  direct("block", blockable.length) || undefined
                }
                disabled={busy || !blockable.length}
                onClick={() =>
                  setPending(blockable.map((t) => rule(t.rawTag, "block")))
                }
              >
                <Icon name="block" />
                批量屏蔽
              </button>
              <select
                aria-label="批量改分类"
                value=""
                disabled={busy || !editable.length || ambiguous}
                onKeyDown={(event) => {
                  // 原生下拉每次选择后回到占位项。长按方向键或按首字查找
                  // 可能再次触发 change，在单词免确认时直接写入。
                  const { key, nativeEvent } = event;
                  if (
                    event.repeat &&
                    !nativeEvent.isComposing &&
                    nativeEvent.keyCode !== 229 &&
                    (key.startsWith("Arrow") ||
                      ["Home", "End", "PageUp", "PageDown"].includes(key) ||
                      (key.length === 1 &&
                        !event.ctrlKey &&
                        !event.metaKey &&
                        !event.altKey)) &&
                    direct("map", editable.length, categoryAction)
                  )
                    event.preventDefault();
                }}
                onChange={(e) => {
                  if (ambiguous) return;
                  const target = categoryOf(e.currentTarget.value);
                  if (target)
                    setPending(
                      editable.map((t) => ({
                        rawTag: t.rawTag,
                        namespace: target,
                        action: "map",
                        name: t.name || t.rawTag,
                      })),
                    );
                }}
              >
                <option value="">批量改分类</option>
                {categories.map(([k, label]) => (
                  <option key={k} value={k}>
                    {label}
                  </option>
                ))}
              </select>
            </div>
            <p className="tag-settings-hint">
              批量操作限筛选结果，跳过已屏蔽词。取消勾选仅本次排除，编辑与屏蔽会记住。
              {ambiguous &&
                "选中词有多个次级 Tag 目标，请逐词修改或取消勾选后批量改分类。"}
            </p>
          </div>
          <div className="import-grid import-grid-head">
            <span>包含</span>
            <span>显示名称 / 原词</span>
            <span>操作</span>
            <span>分类</span>
            <span>频次</span>
            <span>处理方式</span>
          </div>
          {show.map((t) => {
            const category = categoryOf(t.namespace);
            const blocked = t.actions.has("blocked");
            const skipped = excluded.has(t.rawTag);
            const reason = (
              t.variants.length > 1
                ? [t.reason].filter(Boolean)
                : [...t.reasons]
            )
              .map((r) => reasons[r] ?? r)
              .join("、");
            return (
              <div
                className="import-grid"
                key={t.rawTag}
                data-excluded={skipped}
                data-blocked={blocked}
              >
                <input
                  aria-label={"本次包含 " + t.rawTag}
                  type="checkbox"
                  disabled={busy}
                  checked={!skipped}
                  onChange={(e) => toggle([t], e.currentTarget.checked)}
                />
                <div className="import-name">
                  <strong>
                    {t.name ? displayTagName(t.namespace, t.name) : t.rawTag}
                  </strong>
                  {t.name && t.name !== t.rawTag && <small>{t.rawTag}</small>}
                  {t.variants.slice(1).map((v, i) => {
                    const category = categoryOf(v.namespace);
                    return (
                      <small key={i}>
                        {v.reason === "previous_mapping" ? "沿用" : "另有"} ·{" "}
                        {category ? tagNames[category] : "待指定"} ·{" "}
                        {v.name
                          ? displayTagName(v.namespace, v.name)
                          : v.rawTag}
                        （{actionNames[v.action] ?? v.action}）
                      </small>
                    );
                  })}
                </div>
                <div className="tag-settings-buttons">
                  {!blocked && (
                    <button
                      disabled={busy}
                      title="修改次级 Tag"
                      aria-label={"修改次级 Tag " + t.rawTag}
                      onClick={() =>
                        setEditing({
                          rawTag: t.rawTag,
                          action: "map",
                          name: t.name || t.rawTag,
                          namespace: category,
                        })
                      }
                    >
                      <Icon name="edit" />
                      修改次级 Tag
                    </button>
                  )}
                  {!t.actions.has("alias_ignored") && (
                    <button
                      disabled={busy}
                      data-tag-direct-write={
                        rowDirect[blocked ? "clear" : "block"] || undefined
                      }
                      title={blocked ? "取消屏蔽" : "屏蔽"}
                      className={blocked ? "import-restore" : "import-block"}
                      aria-label={(blocked ? "取消屏蔽 " : "屏蔽 ") + t.rawTag}
                      onClick={() =>
                        setPending([
                          rule(t.rawTag, blocked ? "clear" : "block"),
                        ])
                      }
                    >
                      <Icon name={blocked ? "eye" : "block"} />
                      {blocked ? "恢复" : "屏蔽"}
                    </button>
                  )}
                </div>
                <span>
                  {category
                    ? category === "ip"
                      ? "原作"
                      : tagNames[category]
                    : "待指定"}
                </span>
                <span>{t.n} 部</span>
                <span className="import-status" title={reason}>
                  {blocked
                    ? skipped
                      ? "已屏蔽 · 本次排除"
                      : "已屏蔽"
                    : skipped
                      ? "本次排除"
                      : t.variants.length > 1
                        ? (actionNames[t.action] ?? t.action)
                        : [...t.actions]
                            .map((a) => actionNames[a] ?? a)
                            .join(" / ")}
                  {!skipped && !blocked && reason && <small>{reason}</small>}
                </span>
              </div>
            );
          })}
          {visible.length > limit && (
            <button onClick={() => setLimit(limit + 80)}>
              显示更多（剩余 {visible.length - limit}）
            </button>
          )}
          {!visible.length && (
            <p className="tag-settings-hint">没有匹配的原词。</p>
          )}
        </div>
      ) : (
        <p className="import-empty">
          {count
            ? "样本没有可显示的词，请查看逐部明细。"
            : "未找到可导入的作品，请核对检查范围、附带文件和压缩包选项。"}
        </p>
      )}
      <footer>
        <div role="status">
          {updating ? (
            <Checking label={updating} />
          ) : (
            notice ||
            `样本拟采纳 ${sample.counts.added} 项 · 待选 ${sample.counts.pending} 项 · 本次排除 ${excluded.size} 词`
          )}
        </div>
        <div className="tag-settings-buttons">
          {validWorks > count && count > 0 && (
            <button disabled={busy} onClick={() => apply(true)}>
              扩大到所选范围（{validWorks} 部）
            </button>
          )}
          {count > 0 && (
            <button
              className="primary"
              disabled={busy}
              onClick={() => apply(false)}
            >
              仅导入样本（{count} 部）
            </button>
          )}
          {!count && <button onClick={pause}>返回</button>}
        </div>
      </footer>
      {editing && (
        <MappingEditor
          direct={direct("map")}
          entry={editing}
          busy={busy}
          close={() => setEditing(undefined)}
          save={(value) => setPending([value])}
        />
      )}
      {pending && (
        <RuleConfirm
          libraryUid={selection.libraryUid}
          changes={pending}
          busy={busy}
          cancellableBatchIds={cancellableBatchIds}
          action={
            pending[0].action === "map" && !editing ? categoryAction : undefined
          }
          onCancel={() => setPending(undefined)}
          onConfirm={(ids) => save(pending, ids)}
        />
      )}
      {details && (
        <Modal
          title={details}
          className="tag-settings-dialog import-details"
          onClose={() => setDetails(undefined)}
        >
          <h2>{details}</h2>
          {details === "逐部明细" ? (
            <>
              <Counts counts={sample.counts} preview />
              <p className="tag-settings-hint">
                已有、屏蔽、待选和拟采纳按作品与 Tag
                计数，冲突、失败和跳过按作品计。
              </p>
            </>
          ) : (
            <p className="tag-settings-hint">
              列出前 100 部存在异常的作品，含部分版本仍有效的作品。
            </p>
          )}
          <WorkDetails works={details === "逐部明细" ? sample.works : issues} />
          <div className="dialog-actions">
            <button onClick={() => setDetails(undefined)}>返回预览</button>
          </div>
        </Modal>
      )}
    </Modal>
  );
}
