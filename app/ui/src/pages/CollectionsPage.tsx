import { BrowseToolbar } from "../components/BrowseToolbar";
import { useState, type ComponentProps } from "react";
import { ContextMenu, type MenuAnchor } from "../components/ContextMenu";
import { ConfirmDialog, Modal } from "../components/Feedback";
import { Icon } from "../components/Icon";
import { MoreMenu } from "../components/ToolbarPopover";
import { commands, toIpcError, type SmartCollection } from "../ipc";
import { useFeedback } from "../state/feedback";
import { useResource } from "../state/useResource";
import { Collage } from "../components/Collage";

import { CollageScaleSwitch, useCardScale } from "../components/CardScale";
export function CollectionsPage({
  refresh,
  choose,
  onChanged,
  ...cover
}: Omit<ComponentProps<typeof Collage>, "item"> & {
  refresh: number;
  choose: (item: SmartCollection) => void;
  onChanged?: () => void;
}) {
  const { report } = useFeedback();
  const { scale, setScale, attach } = useCardScale();
  const [menu, setMenu] = useState<{
    anchor: MenuAnchor;
    item: SmartCollection;
  }>();
  const [removing, setRemoving] = useState<SmartCollection>();
  const [renaming, setRenaming] = useState<SmartCollection>();
  const [name, setName] = useState("");
  const [errorMsg, setErrorMsg] = useState("");
  const [busy, setBusy] = useState(false);
  const { value, error, reload } = useResource(
    commands.collectionsList,
    refresh,
  );

  async function remove(item: SmartCollection) {
    if (busy) return;
    setBusy(true);
    try {
      await commands.collectionsDelete({ id: item.id });
      setRemoving(undefined);
      reload();
      onChanged?.();
    } catch (e) {
      report(e);
    } finally {
      setBusy(false);
    }
  }

  async function saveRename() {
    if (!renaming || busy) return;
    const trimmed = name.trim();
    if (!trimmed) {
      setErrorMsg("请输入合集名称");
      return;
    }
    setBusy(true);
    try {
      await commands.collectionsUpdate({ id: renaming.id, name: trimmed });
      setRenaming(undefined);
      reload();
      onChanged?.();
    } catch (e) {
      const err = toIpcError(e);
      setErrorMsg(err.code === "conflict" ? "合集名称已存在" : err.message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="series-page">
      <BrowseToolbar title="合集" label="合集工具栏">
        <MoreMenu
          items={[
            {
              label: "刷新合集",
              icon: "refresh",
              run: reload,
            },
            {
              label: "重置卡片大小",
              icon: "reset",
              run: () => setScale("medium"),
            },
          ]}
        >
          {" "}
          <CollageScaleSwitch value={scale} onChange={setScale} />
        </MoreMenu>
      </BrowseToolbar>
      {error ? (
        <button type="button" onClick={reload}>
          <Icon name="refresh" />
          重新加载
        </button>
      ) : !value ? (
        "正在加载…"
      ) : !value.length ? (
        <p className="muted">
          在资料库中保存搜索或筛选条件，即可创建智能合集。
        </p>
      ) : (
        <div
          ref={attach}
          className="series-wall collage-wall"
          data-scale={scale}
        >
          {value.map((item) => (
            <article
              key={item.id}
              data-scroll-anchor={item.id}
              onContextMenu={(e) => {
                e.preventDefault();
                setMenu({
                  item,
                  anchor: {
                    x: e.clientX,
                    y: e.clientY,
                    trigger: e.currentTarget,
                  },
                });
              }}
            >
              <button
                type="button"
                className="series-book cover-tile"
                onClick={() => choose(item)}
              >
                <Collage item={item} {...cover} />
                <span className="tile-label">
                  <span className="tile-title">{item.name}</span>
                  <span className="tile-meta">{item.count} 部作品</span>
                </span>
              </button>
            </article>
          ))}
        </div>
      )}
      {menu && (
        <ContextMenu
          label="合集操作"
          anchor={menu.anchor}
          onClose={() => setMenu(undefined)}
          items={[
            { label: "打开合集", run: () => choose(menu.item) },
            {
              label: "重命名",
              run: () => {
                setRenaming(menu.item);
                setName(menu.item.name);
                setErrorMsg("");
              },
            },
            { label: "删除合集", run: () => setRemoving(menu.item) },
          ]}
        />
      )}
      {removing && (
        <ConfirmDialog
          title="删除合集"
          message={"确定删除合集「" + removing.name + "」？作品会保留。"}
          action="删除"
          busy={busy}
          onCancel={() => {
            if (!busy) setRemoving(undefined);
          }}
          onConfirm={() => void remove(removing)}
        />
      )}
      {renaming && (
        <Modal
          title="重命名合集"
          className="confirm-dialog"
          onClose={() => {
            if (!busy) setRenaming(undefined);
          }}
        >
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void saveRename();
            }}
          >
            <h2>重命名合集</h2>
            <label>
              合集名称
              <input
                autoFocus
                value={name}
                onChange={(e) => {
                  setName(e.target.value);
                  setErrorMsg("");
                }}
              />
            </label>
            {errorMsg && <p role="alert">{errorMsg}</p>}
            <div className="dialog-actions">
              <button
                type="button"
                disabled={busy}
                onClick={() => setRenaming(undefined)}
              >
                取消
              </button>
              <button type="submit" className="primary" disabled={busy}>
                保存
              </button>
            </div>
          </form>
        </Modal>
      )}
    </section>
  );
}
