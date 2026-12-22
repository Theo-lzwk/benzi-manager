import { commands, type SmartCollection } from "../ipc";
import { useResource } from "../state/useResource";
import { Collage } from "./Collage";
import type { ComponentProps } from "react";
import { Icon } from "../components/Icon";

export function CollectionsPage({
  refresh,
  choose,
  ...cover
}: Omit<ComponentProps<typeof Collage>, "item"> & {
  refresh: number;
  choose: (item: SmartCollection) => void;
}) {
  const { value, error, reload } = useResource(
    commands.collectionsList,
    refresh,
  );
  return (
    <section className="series-page">
      <div className="page-heading">
        <h2>合集</h2>
      </div>
      {error ? (
        <button onClick={reload}>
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
        <div className="series-wall collage-wall">
          {value.map((item) => (
            <article key={item.id}>
              <button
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
    </section>
  );
}
