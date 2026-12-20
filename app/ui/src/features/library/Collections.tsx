import { useEffect, useState } from "react";
import { ContextMenu, type MenuAnchor } from "../../components/ContextMenu";
import { ConfirmDialog, Modal } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import {
  commands,
  toIpcError,
  type LibraryQuery,
  type SmartCollection,
  type SeriesDto,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useSidebarGroup, useUiPref } from "../../state/uiPrefs";
import type { LibraryFilters } from "./useLibraryFilters";

function matches(a: LibraryQuery, b: LibraryQuery) {
  return (Object.keys(a) as (keyof LibraryQuery)[]).every(
    (key) =>
      key === "randomSeed" || JSON.stringify(a[key]) === JSON.stringify(b[key]),
  );
}

type Dialog =
  { kind: "create" } | { kind: "rename" | "delete"; item: SmartCollection };

export function useCollections(
  filters: LibraryFilters,
  revision: number,
  inLibrary: boolean,
  jump: () => void,
) {
  const [expanded, toggle] = useSidebarGroup("collections");
  const [seriesOpen, toggleSeries] = useSidebarGroup("series");
  const [series, setSeries] = useState<SeriesDto[]>([]);
  const [sidebar] = useUiPref("sidebar.collapsed");
  const collapsed = sidebar === "true";
  const open = collapsed || expanded;
  const [items, setItems] = useState<SmartCollection[]>([]);
  const [reload, setReload] = useState(0);
  const [loaded, setLoaded] = useState<{ revision: number; reload: number }>();
  // 刷新期间保留侧栏布局，但不能应用可能含有已删除标签的快照。
  const stale = loaded?.revision !== revision || loaded.reload !== reload;
  const [menu, setMenu] = useState<{
    anchor: MenuAnchor;
    item: SmartCollection;
  }>();
  const [dialog, setDialog] = useState<Dialog>();
  const [name, setName] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const { report, notify } = useFeedback();
  useEffect(() => {
    if (collapsed || !seriesOpen) return;
    let active = true;
    void commands.seriesList({ query: null, limit: 200 }).then(
      (rows) => {
        if (active) setSeries(rows);
      },
      (err) => {
        if (active) report(err);
      },
    );
    return () => {
      active = false;
    };
  }, [revision, seriesOpen, collapsed, report]);
  const { query, snapshot } = filters;
  const selected = items.find((item) => item.id === snapshot.collectionId);
  const dirty = selected && !matches(query, selected.query);
  const highlighted =
    inLibrary && open && selected && !dirty ? selected.id : undefined;

  useEffect(() => {
    if (!open) return;
    let active = true;
    void commands.collectionsList().then(
      (rows) => {
        if (active) {
          setItems(rows);
          setLoaded({ revision, reload });
        }
      },
      (failure: unknown) => {
        if (active) report(failure);
      },
    );
    return () => {
      active = false;
    };
  }, [open, revision, reload, report]);

  function show(next: Dialog) {
    setName(next.kind === "rename" ? next.item.name : "");
    setError("");
    setDialog(next);
  }
  async function run(operation: () => Promise<unknown>) {
    if (busy) return;
    setBusy(true);
    try {
      await operation();
      setDialog(undefined);
      setReload((n) => n + 1);
    } catch (failure) {
      if (toIpcError(failure).code === "conflict") setError("合集名称已存在");
      else report(failure);
    } finally {
      setBusy(false);
    }
  }
  function save() {
    if (!dialog || dialog.kind === "delete") return;
    const value = name.trim();
    if (!value) {
      setError("请输入合集名称");
      return;
    }
    if (
      items.some(
        (row) =>
          row.name === value &&
          (dialog.kind === "create" || row.id !== dialog.item.id),
      )
    ) {
      setError("合集名称已存在");
      return;
    }
    void run(async () => {
      if (dialog.kind === "create") {
        const { id } = await commands.collectionsCreate({ name: value, query });
        filters.associate(id);
        if (!open) toggle();
      } else
        await commands.collectionsUpdate({ id: dialog.item.id, name: value });
    });
  }
  function update(id: number) {
    void run(async () => {
      await commands.collectionsUpdate({ id, query });
      setItems((rows) =>
        rows.map((row) => (row.id === id ? { ...row, query } : row)),
      );
      filters.associate(id);
      notify("合集已更新");
    });
  }
  function choose(item: SmartCollection) {
    jump();
    filters.restoreSnapshot({
      query: item.query,
      aliasOverride: item.query.expandAliases,
      collectionId: item.id,
      tags: item.tags,
      seriesName: item.seriesName ?? undefined,
      ready: true,
    });
    for (const label of item.missingTags)
      notify("合集里的标签「" + label + "」已不存在，已忽略");
  }
  const index = items.findIndex((row) => row.id === menu?.item.id);
  const title = dialog?.kind === "rename" ? "重命名合集" : "保存为合集";
  return {
    highlighted,
    actions: (hasConditions: boolean) =>
      hasConditions || query.text || dirty ? (
        <div className="collection-actions">
          {dirty && (
            <button
              type="button"
              disabled={busy}
              title={"更新「" + selected.name + "」"}
              onClick={() => update(selected.id)}
            >
              更新合集
            </button>
          )}
          {(hasConditions || query.text) && (
            <button type="button" onClick={() => show({ kind: "create" })}>
              保存为合集
            </button>
          )}
        </div>
      ) : null,
    sidebar: (
      <>
        {!collapsed && (
          <button type="button" aria-expanded={open} onClick={toggle}>
            <Icon name="chevron" />
            合集
          </button>
        )}
        {open && items.length > 0 && (
          <div className="sidebar-children collection-list">
            {items.map((item) => (
              <button
                type="button"
                key={item.id}
                title={item.name}
                aria-label={collapsed ? item.name : undefined}
                disabled={stale}
                aria-current={highlighted === item.id ? "page" : undefined}
                onClick={() => choose(item)}
                onContextMenu={(event) => {
                  event.preventDefault();
                  if (stale || busy) return;
                  setMenu({
                    item,
                    anchor: {
                      x: event.clientX,
                      y: event.clientY,
                      trigger: event.currentTarget,
                    },
                  });
                }}
              >
                {collapsed ? <Icon name="folder" /> : <span>{item.name}</span>}
                <span className="sidebar-count">{item.count}</span>
              </button>
            ))}
          </div>
        )}
        {!collapsed && (
          <>
            <button
              type="button"
              aria-expanded={seriesOpen}
              onClick={toggleSeries}
            >
              <Icon name="chevron" />
              系列
            </button>
            {seriesOpen && (
              <div className="sidebar-children series-list">
                {series.map((item) => (
                  <button
                    type="button"
                    key={item.seriesId}
                    title={item.name}
                    aria-current={
                      inLibrary && query.seriesId === item.seriesId
                        ? "page"
                        : undefined
                    }
                    onClick={() => {
                      jump();
                      filters.showOnly(item);
                    }}
                  >
                    <Icon name="series" />
                    <span>{item.name}</span>
                    <span className="sidebar-count">{item.workCount}</span>
                  </button>
                ))}
              </div>
            )}
          </>
        )}
        {menu && (
          <ContextMenu
            label="合集操作"
            anchor={menu.anchor}
            onClose={() => setMenu(undefined)}
            items={[
              {
                label: "重命名",
                run: () => show({ kind: "rename", item: menu.item }),
              },
              {
                label: "用当前筛选更新",
                disabled: busy,
                run: () => update(menu.item.id),
              },
              ...[-1, 1].map((delta) => ({
                label: delta < 0 ? "上移" : "下移",
                disabled:
                  busy || index + delta < 0 || index + delta >= items.length,
                run: () =>
                  void run(() =>
                    commands.collectionsMove({
                      id: menu.item.id,
                      position: index + delta,
                    }),
                  ),
              })),
              {
                label: "删除",
                run: () => show({ kind: "delete", item: menu.item }),
              },
            ]}
          />
        )}
      </>
    ),
    dialog:
      dialog &&
      (dialog.kind === "delete" ? (
        <ConfirmDialog
          title="删除合集"
          message={"确定删除合集「" + dialog.item.name + "」？作品会保留。"}
          action="删除"
          busy={busy}
          onCancel={() => setDialog(undefined)}
          onConfirm={() =>
            void run(() => commands.collectionsDelete({ id: dialog.item.id }))
          }
        />
      ) : (
        <Modal
          title={title}
          className="confirm-dialog"
          onClose={() => {
            if (!busy) setDialog(undefined);
          }}
        >
          <form
            onSubmit={(event) => {
              event.preventDefault();
              save();
            }}
          >
            <h2>{title}</h2>
            <label>
              合集名称{" "}
              <input
                autoFocus
                value={name}
                onChange={(event) => {
                  setName(event.target.value);
                  setError("");
                }}
              />
            </label>
            {error && <p role="alert">{error}</p>}
            <div className="dialog-actions">
              <button
                type="button"
                disabled={busy}
                onClick={() => setDialog(undefined)}
              >
                取消
              </button>
              <button type="submit" className="primary" disabled={busy}>
                保存
              </button>
            </div>
          </form>
        </Modal>
      )),
  };
}
