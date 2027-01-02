import { addOne } from "./tagAddition";
import { useReadingTags } from "../readingTags/useReadingTags";
import {
  ReadingTagsPanel,
  useWorkTagInputGuard,
} from "../readingTags/ReadingTagsPanel";
import { ConfirmDialog } from "../../components/Feedback";
import { trackWrite } from "../../state/pendingWrites";
import { TagEditor } from "./TagEditor";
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
  tagsOnly = false,
  readingVisible = true,
  suggestionsRevision = 0,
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
  tagsOnly?: boolean;
  readingVisible?: boolean;
  suggestionsRevision?: number;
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
  const loaded =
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
  const reading = useReadingTags(
    workId,
    readingVisible,
    refresh + suggestionsRevision,
  );
  const suggestions = reading.snapshot?.suggestions;
  const detail =
    loaded?.card.id === workId
      ? { ...loaded, tags: reading.formal(loaded.tags) }
      : undefined;
  const action = useSuggestionAction();
  function decide(id: number, accept: boolean) {
    void action.run(
      () => decideSuggestions([id], accept),
      1,
      () => {
        reading.invalidate();
        reload();
      },
    );
  }
  const card = detail?.card;
  const extraTags =
    detail?.tags.filter(({ tag }) => !META_NAMESPACES.has(tag.namespace)) ?? [];
  const extraSuggestions =
    suggestions?.filter((item) => !META_NAMESPACES.has(item.namespace)) ?? [];
  const current = detail?.editions.find(
    (e) => e.id === (editionId ?? card?.primaryEditionId),
  );
  const currentId = current?.status === "ok" ? current.id : undefined;
  const ads = useSummaryAds(tagsOnly ? undefined : currentId, refresh);
  const title = tagsOnly ? "作品标签" : "作品摘要";
  const [remove, setRemove] = useState<TagDto>();
  const [saving, setSaving] = useState(false);
  const busy = saving || action.busy || !!reading.pending;
  async function edit(command: () => Promise<unknown>, onFailure = report) {
    if (busy) return false;
    setSaving(true);
    try {
      await trackWrite(command());
      setRemove(undefined);
      reading.invalidate();
      reload();
      return true;
    } catch (error) {
      onFailure(error);
      return false;
    } finally {
      setSaving(false);
    }
  }
  const { guard, onOutsidePress, invalidatePending } = useWorkTagInputGuard();
  const dialog = (
    <Modal title={title} onClose={close} className="detail-drawer">
      <div className="drawer-bar">
        <h2>{title}</h2>
        {!tagsOnly && detail && card && (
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
          aria-label={tagsOnly ? "关闭标签" : "关闭摘要"}
          onKeyDown={(event) => {
            // 采纳最后一项后焦点可能回到这里，按住回车不能连带关抽屉。
            if (event.repeat && event.key === "Enter") event.preventDefault();
          }}
        >
          <Icon name="close" />
        </button>
      </div>
      {detail && card ? (
        <div className="drawer-body">
          {tagsOnly ? (
            <section className="reading-formal">
              <h3>{card.title}</h3>
              <ul className="detail-tags" data-tag-actions>
                {detail.tags.map(({ tag, source }) => (
                  <TagChip
                    key={tag.id}
                    kind="work"
                    variant="removable"
                    label={tagNames[tag.namespace] + "：" + tag.name}
                    tagId={tag.id}
                    automatic={source !== "manual"}
                    highlighted={false}
                    busy={busy}
                    onActivate={() => onFilterTag(tag)}
                    onRemove={() => setRemove(tag)}
                  />
                ))}
              </ul>
              {!detail.tags.length && <p className="muted">暂无 Tag</p>}
              {!!suggestions?.length && (
                <SuggestionTags
                  items={suggestions}
                  busy={busy}
                  decide={decide}
                  summary
                />
              )}
              <TagEditor
                invalidatePress={invalidatePending}
                target={workId}
                disabled={busy}
                add={(choice, onFailure) =>
                  edit(() => addOne(workId, choice), onFailure)
                }
              />
              {remove && (
                <ConfirmDialog
                  title={"移除「" + remove.name + "」？"}
                  message="仅从本作移除，以后不会自动加回。可按同一分类手动添加来恢复。"
                  action="确认移除"
                  busy={busy}
                  onCancel={() => setRemove(undefined)}
                  onConfirm={() =>
                    void edit(() =>
                      commands.workRemoveTag({ workId, tagId: remove.id }),
                    )
                  }
                />
              )}
            </section>
          ) : (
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
                  {(["author", "circle", "ip", "language"] as const).map(
                    (ns) => {
                      const label = ns === "ip" ? "原作" : tagNames[ns];
                      const confirmed = detail.tags.filter(
                        (entry) => entry.tag.namespace === ns,
                      );
                      const pending =
                        suggestions?.filter((item) => item.namespace === ns) ??
                        [];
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
                                      busy={action.busy || !!reading.pending}
                                      onDecide={(accept) =>
                                        decide(item.id, accept)
                                      }
                                    />
                                  </ul>
                                ))}
                              </>
                            )}
                          </dd>
                        </div>
                      );
                    },
                  )}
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
                    busy={action.busy || !!reading.pending}
                    decide={decide}
                  />
                )}
              </div>
            </div>
          )}
          {readingVisible && (
            <ReadingTagsPanel
              reading={reading}
              onOutsidePress={onOutsidePress}
              disabled={busy}
            />
          )}
          {tagsOnly ? null : current?.status === "ok" ? (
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
  return (
    <div style={{ display: "contents" }} {...guard}>
      {dialog}
    </div>
  );
}
