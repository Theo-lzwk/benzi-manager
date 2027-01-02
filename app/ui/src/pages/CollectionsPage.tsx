import { useState, type ComponentProps } from "react";
import { BrowseToolbar } from "../components/BrowseToolbar";
import {
  buttonAnchor,
  ContextMenu,
  type MenuAnchor,
} from "../components/ContextMenu";
import { Icon } from "../components/Icon";
import { MoreMenu } from "../components/ToolbarPopover";
import type { SmartCollection } from "../ipc";
import { Collage } from "../components/Collage";
import { CollageScaleSwitch, useCardScale } from "../components/CardScale";
import type { useCollections } from "../features/library/Collections";

export function CollectionsPage({
  collections,
  choose,
  ...cover
}: Omit<ComponentProps<typeof Collage>, "item"> & {
  collections: ReturnType<typeof useCollections>;
  choose: (item: SmartCollection) => void;
}) {
  const { scale, setScale, attach } = useCardScale();
  const [menu, setMenu] = useState<{
    anchor: MenuAnchor;
    item: SmartCollection;
  }>();
  const {
    items,
    stale,
    busy,
    loadError,
    refresh,
    show,
    move,
    guard,
    onOutsidePress,
    ready,
  } = collections;
  const index = menu ? items.indexOf(menu.item) : -1;
  const blocked = stale || busy || !ready;

  return (
    <section className="series-page collections-page" {...guard}>
      <BrowseToolbar title="合集" label="合集工具栏">
        <MoreMenu
          items={[
            {
              label: "刷新合集",
              icon: "refresh",
              run: refresh,
              disabled: busy,
            },
            {
              label: "重置卡片大小",
              icon: "reset",
              run: () => setScale("medium"),
            },
          ]}
        >
          <CollageScaleSwitch value={scale} onChange={setScale} />
        </MoreMenu>
      </BrowseToolbar>
      {loadError ? (
        <button type="button" onClick={refresh}>
          <Icon name="refresh" />
          重新加载
        </button>
      ) : !items.length && stale ? (
        <p role="status">正在加载…</p>
      ) : !items.length ? (
        <p className="muted">
          在资料库中保存搜索或筛选条件，即可创建智能合集。
        </p>
      ) : (
        <div
          ref={attach}
          className="series-wall collage-wall"
          data-scale={scale}
          aria-busy={stale || busy}
        >
          {items.map((item) => (
            <article
              key={item.id}
              data-scroll-anchor={item.id}
              onContextMenu={(event) => {
                event.preventDefault();
                if (blocked) return;
                setMenu({
                  item,
                  anchor: {
                    x: event.clientX,
                    y: event.clientY,
                    trigger: event.currentTarget.querySelector("button"),
                  },
                });
              }}
            >
              <button
                type="button"
                title={item.name}
                className="series-book cover-tile"
                disabled={blocked}
                onClick={() => choose(item)}
              >
                <Collage item={item} {...cover} />
                <span className="tile-label">
                  <span className="tile-title">{item.name}</span>
                  <span className="tile-meta">{item.count} 部作品</span>
                </span>
              </button>
              <button
                type="button"
                className="collection-menu"
                disabled={blocked}
                aria-haspopup="menu"
                aria-expanded={!blocked && menu?.item === item}
                aria-label={"管理合集「" + item.name + "」"}
                onClick={(event) =>
                  setMenu({ item, anchor: buttonAnchor(event.currentTarget) })
                }
              >
                <Icon name="moreVertical" />
              </button>
            </article>
          ))}
        </div>
      )}
      {menu && !blocked && index >= 0 && (
        <ContextMenu
          label="合集操作"
          anchor={menu.anchor}
          dismissOnly
          onOutsidePress={onOutsidePress}
          onClose={() => setMenu(undefined)}
          items={[
            { label: "打开合集", run: () => choose(menu.item) },
            {
              label: "重命名",
              run: () => show({ kind: "rename", item: menu.item }),
            },
            {
              label: "用当前筛选更新",
              run: () => show({ kind: "update", item: menu.item }),
            },
            {
              label: "上移",
              disabled: index === 0,
              run: () => move(menu.item, index - 1),
            },
            {
              label: "下移",
              disabled: index === items.length - 1,
              run: () => move(menu.item, index + 1),
            },
            {
              label: "删除合集",
              run: () => show({ kind: "delete", item: menu.item }),
            },
          ]}
        />
      )}
    </section>
  );
}
