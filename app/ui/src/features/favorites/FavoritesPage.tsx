import { BrowseToolbar } from "../../components/BrowseToolbar";
import { MoreMenu } from "../../components/ToolbarPopover";
import { usePageState } from "../../state/pageMemory";
import { useCardScale, CollageScaleSwitch } from "../../components/CardScale";
import { useCardPreference } from "../../components/CardPreferences";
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

function groupByWork(items: FavoriteDto[]) {
  const groups = new Map<WorkId, FavoriteDto[]>();
  for (const item of items) {
    const group = groups.get(item.workId);
    if (group) group.push(item);
    else groups.set(item.workId, [item]);
  }
  return Array.from(groups);
}

export function FavoritesPage({
  revision,
  openViewer,
  openDetail,
}: Actions & { revision: number }) {
  const [offset, setOffset] = usePageState("favoritesOffset", 0);
  const load = useCallback(async () => {
    const result = await commands.favoritesList({ offset, limit });
    return { ...result, offset };
  }, [offset]);
  const { value, error, reload } = useResource(load, revision);
  // 只按当前分页已接受的响应回退，过期请求不能改动页码。
  if (offset && value?.offset === offset && value.total <= offset)
    setOffset(Math.max(0, Math.floor((value.total - 1) / limit) * limit));
  const { scale, setScale, attach } = useCardScale();
  const fit = useCardPreference("coverFit");
  const scroll = useRef<HTMLElement>(null);
  const connect = useCallback(
    (node: HTMLElement | null) => {
      scroll.current = node;
      attach(node);
    },
    [attach],
  );
  function turn(next: number) {
    setOffset(next);
    if (scroll.current) scroll.current.scrollTop = 0;
  }
  return (
    <section
      className="favorites-page"
      aria-label="收藏"
      ref={connect}
      data-scale={scale}
      data-fit={fit}
    >
      <BrowseToolbar title="收藏" label="收藏工具栏">
        <MoreMenu items={[]}>
          <CollageScaleSwitch value={scale} onChange={setScale} />
        </MoreMenu>
      </BrowseToolbar>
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
          {groupByWork(value.items).map(([workId, items]) => (
            <section className="favorite-group" key={workId}>
              <header className="favorite-group-header">
                <button type="button" onClick={() => openDetail(workId)}>
                  {items[0].workTitle}
                </button>
                <span>共 {items.length} 页</span>
              </header>
              <div className="favorites-grid">
                {items.map((item) => (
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
            </section>
          ))}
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
  const missingLabel = deleted ? "该收藏页已不存在或已被删除" : "找不到这一页";
  const pageLabel = `第 ${(preview?.page ?? page) + 1} 页`;
  const actionsLabel = `收藏操作 ${pageLabel} · ${workTitle}`;
  return (
    <article
      ref={ref}
      className="favorite-card"
      data-scroll-anchor={id}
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
        aria-label={`${workTitle} ${pageLabel}`}
        aria-description={missing ? missingLabel : undefined}
        type="button"
        disabled={missing}
        onClick={() => void open()}
      >
        <span className="favorite-preview">
          {missing ? (
            <>
              <Icon name="star" fill="var(--accent)" />
              {missingLabel}
            </>
          ) : near && preview ? (
            <img alt="" src={preview.src} onError={() => setFailed(true)} />
          ) : null}
        </span>
        <span className="favorite-page-label">{pageLabel}</span>
      </button>
      <button
        type="button"
        className="favorite-actions"
        aria-label={actionsLabel}
        aria-haspopup="menu"
        onClick={(e) => {
          const trigger = e.currentTarget;
          const rect = trigger.getBoundingClientRect();
          setAnchor({ x: rect.left, y: rect.bottom, trigger });
        }}
      >
        <Icon name="moreVertical" width={14} height={14} />
      </button>
      {anchor && (
        <ContextMenu
          label={actionsLabel}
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
