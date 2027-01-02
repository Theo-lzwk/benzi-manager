import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ConfirmDialog, Modal } from "../../components/Feedback";
import {
  commands,
  toIpcError,
  type LibraryQuery,
  type SmartCollection,
  type RootDto,
} from "../../ipc";
import { isFrozen } from "../../ipc/desktop";
import { useFeedback } from "../../state/feedback";
import { useTagInputGuardWithMenu } from "../tags/useTagInputGuard";
import { activeConditions } from "./ActiveFilters";
import { sortLabels } from "./LibraryToolbar";
import { readCollections, type LibraryFilters } from "./useLibraryFilters";

function matches(a: LibraryQuery, b: LibraryQuery) {
  return (Object.keys(a) as (keyof LibraryQuery)[]).every(
    (key) =>
      key === "randomSeed" || JSON.stringify(a[key]) === JSON.stringify(b[key]),
  );
}

type Dialog =
  | { kind: "create" }
  | { kind: "update"; item?: SmartCollection }
  | { kind: "rename" | "delete"; item: SmartCollection };

type Catalog = {
  version: number;
  overview: object | null;
  items?: SmartCollection[];
  error?: string;
};

function unchanged(target: SmartCollection, rows: SmartCollection[]) {
  const latest = rows.find((row) => row.id === target.id);
  return (
    latest &&
    latest.name === target.name &&
    matches(latest.query, target.query) &&
    JSON.stringify(latest.missingTags) === JSON.stringify(target.missingTags)
  );
}

export function useCollections(
  filters: LibraryFilters,
  revision: number,
  inLibrary: boolean,
  inOverview: boolean,
  roots: RootDto[] | undefined,
  deleted: (id: number) => void,
) {
  const [catalog, setCatalog] = useState<Catalog>();
  const [reload, setReload] = useState(0);
  const version = revision + reload;
  // 每次进入总览都重新读目录。仅同一次总览内的后台刷新保留旧布局。
  const overview = useMemo(() => (inOverview ? {} : null), [inOverview]);
  const samePage = !overview || catalog?.overview === overview;
  const current = samePage && catalog?.version === version;
  const stale = !current || !catalog.items;
  const items = samePage ? (catalog?.items ?? []) : [];
  const [dialog, setDialog] = useState<Dialog>();
  const [name, setName] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const { guard, onOutsidePress } = useTagInputGuardWithMenu();
  const { report, notify } = useFeedback();
  // 离开资料库时防抖可能还未到期。总览的确认和保存都以当时输入为准。
  const {
    query: raw,
    aliasOverride,
    ready,
    seriesName,
    tags,
  } = filters.historySnapshot();
  const query = {
    ...raw,
    expandAliases: aliasOverride ?? filters.defaultExpand,
  };
  const selected =
    !stale && ready
      ? items.find((row) => row.id === filters.snapshot.collectionId)
      : undefined;
  const dirty = selected && !matches(query, selected.query);
  const needItems =
    inOverview ||
    dialog?.kind === "update" ||
    (inLibrary && filters.snapshot.collectionId !== undefined);
  const live = useRef<number | undefined>(version);
  useLayoutEffect(() => {
    live.current = version;
    return () => {
      live.current = undefined;
    };
  }, [version]);

  useEffect(() => {
    if (!needItems || current) return;
    let active = true;
    void readCollections().then(
      (rows) => {
        if (active) setCatalog({ version, overview, items: rows });
      },
      (failure: unknown) => {
        if (active) {
          setCatalog({ version, overview, error: toIpcError(failure).message });
          report(failure);
        }
      },
    );
    return () => {
      active = false;
    };
  }, [needItems, current, version, overview, report]);

  function refresh() {
    setReload((n) => n + 1);
  }
  function show(next: Dialog) {
    if (busy || isFrozen()) return;
    setName(next.kind === "rename" ? next.item.name : "");
    setError("");
    setDialog(next);
  }
  function cancel() {
    if (!busy) setDialog(undefined);
  }
  const target = dialog && dialog.kind !== "create" ? dialog.item : undefined;
  const invalid = !!target && (stale || !items.includes(target));
  // 原命令按 ID 操作。提交前复核名称、保存条件和移动次序，过期一律重新选择。
  async function run(
    operation: () => Promise<unknown>,
    item?: SmartCollection,
    moving = false,
  ) {
    if (busy || isFrozen() || (item && (stale || !items.includes(item))))
      return;
    setBusy(true);
    setError("");
    try {
      if (item) {
        const rows = await commands.collectionsList();
        if (live.current === undefined || isFrozen()) return;
        if (
          live.current !== version ||
          !unchanged(item, rows) ||
          (moving &&
            (items.length !== rows.length ||
              rows.some((row, i) => row.id !== items[i].id)))
        ) {
          notify("合集已变化，请重新选择");
          setDialog(undefined);
          refresh();
          return;
        }
      }
      await operation();
      if (live.current === undefined || isFrozen()) return;
      setDialog(undefined);
      refresh();
    } catch (failure) {
      if (live.current === undefined || isFrozen()) return;
      const detail = toIpcError(failure);
      if (
        dialog &&
        (dialog.kind === "rename" || dialog.kind === "create") &&
        detail.code === "conflict"
      )
        setError("合集名称已存在");
      else report(failure);
    } finally {
      setBusy(false);
    }
  }
  function save() {
    if (!dialog || busy || invalid) return;
    if (dialog.kind === "update") {
      if (!target || !ready) return;
      void run(async () => {
        await commands.collectionsUpdate({ id: target.id, query });
        if (live.current === undefined || isFrozen()) return;
        filters.associate(target.id);
        notify("合集已更新");
      }, target);
      return;
    }
    if (dialog.kind === "delete") {
      const id = dialog.item.id;
      void run(async () => {
        await commands.collectionsDelete({ id });
        if (live.current !== undefined && !isFrozen()) deleted(id);
      }, dialog.item);
      return;
    }
    const value = name.trim();
    if (!value) {
      setError("请输入合集名称");
      return;
    }
    if (
      !stale &&
      items.some((row) => row.name === value && row.id !== target?.id)
    ) {
      setError("合集名称已存在");
      return;
    }
    if (dialog.kind === "create") {
      if (!ready) return;
      void run(async () => {
        const { id } = await commands.collectionsCreate({ name: value, query });
        if (live.current !== undefined && !isFrozen()) filters.associate(id);
      });
    } else {
      void run(
        () => commands.collectionsUpdate({ id: dialog.item.id, name: value }),
        dialog.item,
      );
    }
  }
  const title =
    dialog?.kind === "rename"
      ? "重命名合集"
      : dialog?.kind === "update"
        ? "更新合集"
        : "保存为合集";
  const loadError = current ? catalog.error : undefined;
  const summary =
    dialog?.kind === "update" && ready
      ? activeConditions(
          query,
          tags,
          roots?.find((root) => root.id === query.rootId)?.displayName,
          seriesName,
        )
          .map(({ label }) => label)
          .join("、")
      : "";
  return {
    guard,
    onOutsidePress,
    busy,
    stale,
    items,
    loadError,
    refresh,
    show,
    ready,
    move(item: SmartCollection, position: number) {
      if (position < 0 || position >= items.length) return;
      void run(
        () => commands.collectionsMove({ id: item.id, position }),
        item,
        true,
      );
    },
    actions: (hasConditions: boolean) =>
      hasConditions ||
      query.text ||
      dirty ||
      filters.snapshot.collectionId !== undefined ? (
        <div className="collection-actions" {...guard}>
          {(hasConditions || query.text) && (
            <button
              type="button"
              className="save-collection"
              aria-label="保存为合集"
              title="保存为合集"
              disabled={busy}
              onClick={() => show({ kind: "create" })}
            />
          )}
          <button
            type="button"
            className="update-collection"
            aria-label={dirty ? "更新合集" : "更新指定合集"}
            title={dirty ? "更新合集「" + selected.name + "」" : "更新指定合集"}
            disabled={busy}
            onClick={() =>
              show({ kind: "update", item: dirty ? selected : undefined })
            }
          />
        </div>
      ) : null,
    dialog: dialog && (
      <div style={{ display: "contents" }} {...guard}>
        {dialog.kind === "delete" ? (
          <ConfirmDialog
            title="删除合集"
            message={
              invalid
                ? "合集已变化，请取消后重新选择。"
                : "确定删除合集「" + dialog.item.name + "」？作品会保留。"
            }
            action={invalid ? "关闭" : "删除"}
            busy={busy}
            onCancel={cancel}
            onConfirm={invalid ? cancel : save}
          />
        ) : (
          <Modal
            title={title}
            className="confirm-dialog collection-dialog"
            onClose={cancel}
          >
            <form
              onSubmit={(event) => {
                event.preventDefault();
                if (dialog.kind !== "update") save();
              }}
            >
              <h2>{title}</h2>
              {dialog.kind === "update" ? (
                <>
                  {loadError ? (
                    <button type="button" onClick={refresh}>
                      重新加载合集
                    </button>
                  ) : stale || !ready ? (
                    <p role="status">正在核实合集和筛选条件…</p>
                  ) : !items.length ? (
                    <p>还没有合集，请先保存为合集。</p>
                  ) : (
                    <label>
                      要更新的合集
                      <select
                        autoFocus
                        disabled={busy}
                        value={invalid ? "" : (target?.id ?? "")}
                        onChange={(event) => {
                          const item = items.find(
                            (row) =>
                              row.id === Number(event.currentTarget.value),
                          );
                          show({ kind: "update", item });
                        }}
                      >
                        <option value="">请选择合集</option>
                        {items.map((item) => (
                          <option key={item.id} value={item.id}>
                            {item.name}
                          </option>
                        ))}
                      </select>
                    </label>
                  )}
                  {target && !invalid && (
                    <p>
                      将覆盖「{target.name}
                      」原有的搜索、筛选和排序，作品不受影响。
                    </p>
                  )}
                  {ready && (
                    <div className="collection-summary">
                      <div>
                        <span className="muted">搜索</span>{" "}
                        {query.text || "不限"}
                        {query.text &&
                          (query.expandAliases
                            ? "（扩展同义词）"
                            : "（只搜原词）")}
                      </div>
                      <div>
                        <span className="muted">筛选</span> {summary || "不限"}
                      </div>
                      <div>
                        <span className="muted">排序</span>{" "}
                        {sortLabels[query.sort]} ·{" "}
                        {query.descending ? "降序" : "升序"}
                      </div>
                    </div>
                  )}
                </>
              ) : (
                <label>
                  合集名称
                  <input
                    autoFocus
                    disabled={busy}
                    value={name}
                    onChange={(event) => {
                      setName(event.target.value);
                      setError("");
                    }}
                  />
                </label>
              )}
              {invalid && <p role="alert">合集已变化，请重新选择。</p>}
              {error && <p role="alert">{error}</p>}
              <div className="dialog-actions">
                <button type="button" disabled={busy} onClick={cancel}>
                  取消
                </button>
                {dialog.kind === "update" ? (
                  <button
                    type="button"
                    className="primary"
                    disabled={busy || invalid || !target || !ready}
                    onClick={save}
                  >
                    确认更新
                  </button>
                ) : (
                  <button
                    type="submit"
                    className="primary"
                    disabled={busy || invalid}
                  >
                    保存
                  </button>
                )}
              </div>
            </form>
          </Modal>
        )}
      </div>
    ),
  };
}
