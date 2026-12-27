import { TagChip } from "../../components/TagChip";
import { SuggestionTags } from "../suggestions/SuggestionTags";
import { useCallback, useState } from "react";
import { Rating } from "../../components/Rating";
import { useFeedback } from "../../state/feedback";
import { Cover, type PreviewCover } from "../../components/Cover";
import { EditionPages } from "../../components/EditionPages";
import {
  displayDate,
  displaySize,
  formatLabels,
  statusLabels,
} from "../../components/displays";
import { errorMessage, Modal } from "../../components/Feedback";
import { GlossTitle } from "../../components/GlossTitle";
import { Icon } from "../../components/Icon";
import {
  commands,
  type EditionId,
  type TagDto,
  type TagNamespace,
  type WorkId,
} from "../../ipc";
import type { LibraryStore } from "../../state/libraryStore";

import { writeUiPref } from "../../state/uiPrefs";
import { useResource } from "../../state/useResource";
import {
  decideSuggestions,
  useSuggestionAction,
} from "../suggestions/suggestionActions";
import { tagNames } from "./tagNames";

const META_NAMESPACES = new Set<TagNamespace>([
  "author",
  "circle",
  "ip",
  "language",
]);

function useSummaryAds(currentId: EditionId | undefined, refresh: number) {
  const loadAds = useCallback(
    async () =>
      currentId === undefined
        ? undefined
        : {
            id: currentId,
            pages: new Set(await commands.adsPages({ editionId: currentId })),
          },
    [currentId],
  );
  return useResource(loadAds, refresh);
}

export function DetailDrawer({
  workId,
  editionId,
  close,
  onFilterTag,
  openDetail,
  openViewer,
  refresh,
  store,
  preview,
}: {
  workId: WorkId;
  editionId?: EditionId;
  close: () => void;
  onFilterTag: (tag: TagDto) => void;
  openDetail: (id: WorkId) => void;
  openViewer: (id: EditionId, title: string, startPage?: number) => void;
  refresh: number;
  store: LibraryStore;
  preview?: PreviewCover;
}) {
  const load = useCallback(() => commands.workGet({ workId }), [workId]);
  const { value, error, reload, update } = useResource(load, refresh);
  const { report } = useFeedback();
  const [pending, setPending] = useState<number | null>();
  const ratingBusy = pending !== undefined;
  const detail =
    value && ratingBusy
      ? {
          ...value,
          card: { ...value.card, rating: pending },
          ratingSource: pending === null ? null : "manual",
        }
      : value;
  async function rate(rating: number | null) {
    if (ratingBusy) return;
    setPending(rating);
    try {
      await commands.workSetRating({ workId, rating });
      // 封面墙由 libraryChanged 事件刷新。
      update((current) =>
        current.card.id !== workId
          ? current
          : {
              ...current,
              card: { ...current.card, rating },
              ratingSource: rating === null ? null : "manual",
            },
      );
      reload();
    } catch (error) {
      report(error);
    } finally {
      setPending(undefined);
    }
  }
  const loadSuggestions = useCallback(
    () => commands.suggestionsForWork({ workId }),
    [workId],
  );
  const suggestions = useResource(loadSuggestions, refresh);
  const action = useSuggestionAction();
  function decide(id: number, accept: boolean) {
    void action.run(
      () => decideSuggestions([id], accept),
      1,
      () => {
        suggestions.reload();
        reload();
      },
    );
  }
  const card = detail?.card;
  const extraTags =
    detail?.tags.filter(({ tag }) => !META_NAMESPACES.has(tag.namespace)) ?? [];
  const extraSuggestions =
    suggestions.value?.filter((item) => !META_NAMESPACES.has(item.namespace)) ??
    [];
  const current = detail?.editions.find(
    (e) => e.id === (editionId ?? card?.primaryEditionId),
  );
  const currentId = current?.status === "ok" ? current.id : undefined;
  const ads = useSummaryAds(currentId, refresh);
  return (
    <Modal title="作品摘要" onClose={close} className="detail-drawer">
      <div className="drawer-bar">
        <h2>作品摘要</h2>
        {detail && card && (
          <>
            <button
              disabled={current?.status !== "ok"}
              onClick={() => current && openViewer(current.id, card.title)}
            >
              阅读
            </button>
            <button className="primary" onClick={() => openDetail(workId)}>
              进入详情页
            </button>
          </>
        )}
        <button
          type="button"
          autoFocus
          className="icon-button"
          onClick={close}
          aria-label="关闭摘要"
        >
          <Icon name="close" />
        </button>
      </div>
      {detail && card ? (
        <div className="drawer-body">
          <div className="detail-overview">
            <Cover card={card} store={store} preview={preview} large />
            <div className="overview-copy">
              <h3>
                <GlossTitle text={card.title} />
              </h3>
              <dl className="metadata">
                <dt>评分</dt>
                <dd className="summary-rating">
                  <Rating
                    value={card.rating}
                    fromFolder={detail.ratingSource === "folder"}
                    disabled={ratingBusy}
                    onChange={rate}
                  />
                </dd>
                {(["author", "circle", "ip", "language"] as const).map((ns) => {
                  const label = ns === "ip" ? "原作" : tagNames[ns];
                  const confirmed = detail.tags.filter(
                    (entry) => entry.tag.namespace === ns,
                  );
                  const pending =
                    suggestions.value?.filter(
                      (item) => item.namespace === ns,
                    ) ?? [];
                  return (
                    <div key={ns} style={{ display: "contents" }}>
                      <dt>{label}</dt>
                      <dd className="detail-meta-tags" data-namespace={ns}>
                        {!confirmed.length && !pending.length ? (
                          <span className="muted">—</span>
                        ) : (
                          <>
                            {confirmed.map(({ tag }) => (
                              <TagChip
                                key={tag.id}
                                variant="readonly"
                                name={tag.name}
                                label={tag.name}
                                onActivate={() => onFilterTag(tag)}
                              />
                            ))}
                            {pending.map((item) => (
                              <ul
                                key={item.id}
                                aria-label="建议 Tag"
                                className="suggestion-tags inline-suggestion"
                              >
                                <TagChip
                                  variant="pending"
                                  name={item.name}
                                  label={item.name}
                                  summary
                                  lowConfidence={item.confidence < 0.7}
                                  busy={action.busy}
                                  onDecide={(accept) => decide(item.id, accept)}
                                />
                              </ul>
                            ))}
                          </>
                        )}
                      </dd>
                    </div>
                  );
                })}
                {detail.editions.length > 1 && (
                  <>
                    <dt>版本</dt>
                    <dd>{detail.editions.length}</dd>
                  </>
                )}
                <dt>页数</dt>
                <dd>{current?.pageCount ?? card.pageCount}</dd>
                <dt>格式</dt>
                <dd>{formatLabels[current?.format ?? card.format]}</dd>
                <dt>大小</dt>
                <dd>{current ? displaySize(current.sizeBytes) : "—"}</dd>
                <dt>加入时间</dt>
                <dd>{displayDate(card.addedAt)}</dd>
                <dt>上次阅读</dt>
                <dd>{displayDate(card.lastReadAt)}</dd>
              </dl>
              <dl className="summary-tags">
                <dt>Tag</dt>
                <dd>
                  {extraTags.length === 0
                    ? detail.tags.length === 0
                      ? "暂无 Tag"
                      : "—"
                    : extraTags.map(({ tag }) => (
                        <TagChip
                          key={tag.id}
                          variant="readonly"
                          name={tag.name}
                          label={
                            (tag.namespace === "ip"
                              ? "原作"
                              : tagNames[tag.namespace]) +
                            "：" +
                            tag.name
                          }
                          onActivate={() => onFilterTag(tag)}
                        />
                      ))}
                </dd>
              </dl>
              {extraSuggestions.length > 0 && (
                <SuggestionTags
                  summary
                  items={extraSuggestions}
                  busy={action.busy}
                  decide={decide}
                />
              )}
            </div>
          </div>
          {current?.status === "ok" ? (
            ads.error ? (
              <button onClick={ads.reload}>重试读取广告页</button>
            ) : ads.value?.id !== current.id ? (
              <p role="status">正在读取缩略图…</p>
            ) : (
              <EditionPages
                key={current.id}
                id={current.id}
                mode="summary"
                inReader={editionId !== undefined}
                refresh={refresh}
                preview={preview}
                ads={ads.value.pages}
                open={(page) => {
                  if (
                    editionId === undefined &&
                    ads.value?.id === current.id &&
                    ads.value.pages.has(page)
                  )
                    writeUiPref("reader.showAds", "true");
                  openViewer(current.id, card.title, page);
                }}
              />
            )
          ) : (
            <p className="muted">
              {current?.status === "offline"
                ? "请接上硬盘"
                : current
                  ? statusLabels[current.status]
                  : "版本不可用"}
            </p>
          )}
        </div>
      ) : (
        <p className="loading" role="status">
          {error ? errorMessage(error) : "正在读取作品摘要…"}
        </p>
      )}
    </Modal>
  );
}
