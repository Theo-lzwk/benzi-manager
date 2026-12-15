import { useCallback, useEffect, useRef, useState } from "react";
import { ContextMenu, type MenuAnchor } from "../../components/ContextMenu";
import { EmptyState, errorMessage } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import {
  commands,
  pageUrl,
  type EditionId,
  type FavoriteDto,
  type WorkId,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import "./favorites.css";

type Actions = {
  openViewer: (editionId: EditionId, title: string, page: number) => void;
  openDetail: (workId: WorkId) => void;
};
const limit = 60;

export function FavoritesPage({
  revision,
  openViewer,
  openDetail,
}: Actions & { revision: number }) {
  const [offset, setOffset] = useState(0);
  const load = useCallback(async () => {
    const result = await commands.favoritesList({ offset, limit });
    return { ...result, offset };
  }, [offset]);
  const { value, error, reload } = useResource(load, revision);
  // 只按当前分页已接受的响应回退，过期请求不能改动页码。
  if (offset && value?.offset === offset && value.total <= offset)
    setOffset(Math.max(0, Math.floor((value.total - 1) / limit) * limit));
  const scroll = useRef<HTMLElement>(null);
  function turn(next: number) {
    setOffset(next);
    if (scroll.current) scroll.current.scrollTop = 0;
  }
  return (
    <section className="favorites-page" aria-label="收藏" ref={scroll}>
      <div className="page-heading">
        <h2>收藏</h2>
      </div>
      {error ? (
        <EmptyState title={errorMessage(error)}>
          <button type="button" onClick={reload}>
            重试
          </button>
        </EmptyState>
      ) : !value || value.offset !== offset ? (
        <p role="status">正在加载收藏…</p>
      ) : !value.total ? (
        <EmptyState title="还没有收藏。阅读时按 B 收藏当前页。" />
      ) : (
        <>
          <div className="favorites-grid">
            {value.items.map((item) => (
              <Card
                key={item.id}
                item={item}
                revision={revision}
                openViewer={openViewer}
                openDetail={openDetail}
                reload={reload}
              />
            ))}
          </div>
          {value.total > limit && (
            <div className="favorites-pagination">
              <button
                type="button"
                disabled={!offset}
                onClick={() => turn(offset - limit)}
              >
                上一页
              </button>
              {offset / limit + 1} / {Math.ceil(value.total / limit)}
              <button
                type="button"
                disabled={offset + limit >= value.total}
                onClick={() => turn(offset + limit)}
              >
                下一页
              </button>
            </div>
          )}
        </>
      )}
    </section>
  );
}

function Card({
  item,
  revision,
  openViewer,
  openDetail,
  reload,
}: Actions & { item: FavoriteDto; revision: number; reload: () => void }) {
  const { report } = useFeedback();
  const ref = useRef<HTMLElement>(null);
  const [anchor, setAnchor] = useState<MenuAnchor>();
  const [near, setNear] = useState(typeof IntersectionObserver === "undefined");
  const [failed, setFailed] = useState(false);
  const [deleted, setDeleted] = useState(false);
  const [preview, setPreview] = useState<{ src: string; page: number }>();
  const { id, available, workTitle, page } = item;
  useEffect(() => {
    const node = ref.current;
    if (!node || !available) return;
    if (typeof IntersectionObserver === "undefined") return;
    const observer = new IntersectionObserver(
      ([entry]) => setNear(entry.isIntersecting),
      { rootMargin: "400px" },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [available]);
  useEffect(() => {
    let active = true;
    if (near && available) {
      void commands
        .favoritesOpen({ id })
        .then((target) => {
          if (!active) return;
          setDeleted(!target);
          setFailed(false);
          if (target)
            setPreview({
              src: pageUrl(
                target.editionId,
                target.page,
                revision.toString(16),
              ),
              page: target.page,
            });
        })
        .catch((error) => {
          if (active) {
            setFailed(true);
            report(error);
          }
        });
    }
    return () => {
      active = false;
    };
  }, [id, available, near, revision, report]);
  async function open() {
    try {
      const target = await commands.favoritesOpen({ id });
      if (!ref.current) return;
      if (target) openViewer(target.editionId, workTitle, target.page);
      else setDeleted(true);
    } catch (error) {
      report(error);
    }
  }
  const missing = !available || failed || deleted;
  return (
    <article
      ref={ref}
      className="favorite-card"
      onContextMenu={(e) => {
        e.preventDefault();
        setAnchor({
          x: e.clientX,
          y: e.clientY,
          trigger: e.currentTarget.querySelector("button"),
        });
      }}
    >
      <button
        className="favorite-read"
        type="button"
        disabled={missing}
        onClick={() => void open()}
      >
        <span className="favorite-preview">
          {missing ? (
            <>
              <Icon name="star" fill="var(--accent)" />
              {deleted ? "该收藏页已不存在或已被删除" : "找不到这一页"}
            </>
          ) : near && preview ? (
            <img alt="" src={preview.src} onError={() => setFailed(true)} />
          ) : null}
        </span>
        <strong title={workTitle}>{workTitle}</strong>第{" "}
        {(preview?.page ?? page) + 1} 页
      </button>
      <button
        type="button"
        className="favorite-actions"
        aria-label={`收藏操作 ${workTitle}`}
        aria-haspopup="menu"
        onClick={(e) => {
          const trigger = e.currentTarget;
          const rect = trigger.getBoundingClientRect();
          setAnchor({ x: rect.left, y: rect.bottom, trigger });
        }}
      >
        •••
      </button>
      {anchor && (
        <ContextMenu
          label="收藏操作"
          anchor={anchor}
          onClose={() => setAnchor(undefined)}
          items={[
            {
              label: "取消收藏",
              run: () =>
                void commands.favoritesRemove({ id }).then(reload, report),
            },
            { label: "打开作品详情", run: () => openDetail(item.workId) },
          ]}
        />
      )}
    </article>
  );
}
