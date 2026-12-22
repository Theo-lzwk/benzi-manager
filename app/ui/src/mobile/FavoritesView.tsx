import { useColumns } from "./useColumns";
import { useState } from "react";
import { Resource, useMobile, Title } from "./shared";
export function FavoritesView() {
  const { api, open } = useMobile();
  const columns = useColumns();
  const [offset, go] = useState(0);
  return (
    <Resource
      key={offset}
      load={() => api.listFavorites({ offset, limit: 60 })}
    >
      {({ items, total }) => (
        <>
          {!items.length && <p>暂无单页收藏</p>}
          <div className="wall" {...columns}>
            {items.map((f) => (
              <button
                className="card"
                key={f.id}
                disabled={!f.available}
                onClick={() => open({ ...f, page: f.pageIndex })}
              >
                <div className="cover">
                  {f.available ? (
                    <img
                      loading="lazy"
                      alt=""
                      src={api.comicThumbUrl(
                        f.editionId,
                        f.pageIndex,
                        f.coverRev,
                        256,
                      )}
                    />
                  ) : (
                    "不可用"
                  )}
                </div>
                <span>
                  <Title text={f.title} /> · 第 {f.pageIndex + 1} 页
                </span>
              </button>
            ))}
          </div>
          {offset > 0 && (
            <button onClick={() => go(offset - 60)}>上一页</button>
          )}
          {offset + 60 < total && (
            <button onClick={() => go(offset + 60)}>下一页</button>
          )}
        </>
      )}
    </Resource>
  );
}
