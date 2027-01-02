import { useReadingTags } from "../readingTags/useReadingTags";
import {
  ReadingTagsPanel,
  useWorkTagInputGuard,
} from "../readingTags/ReadingTagsPanel";
import {
  buttonAnchor,
  ContextMenu,
  type MenuAnchor,
  type MenuItem,
} from "../../components/ContextMenu";
import { useEditionTrash } from "../library/WorkMenu";
import { TagChip } from "../../components/TagChip";
import { usePreloadSeconds, writeUiPref } from "../../state/uiPrefs";
import { EditionPages } from "../../components/EditionPages";
import { HiddenAds } from "../ads/Ads";
import { OnlineLookup, providerName } from "../tags/OnlineLookup";
import { GlossTitle } from "../../components/GlossTitle";
import {
  useCallback,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import {
  departing,
  departureFailure,
  useNoteDeparture,
} from "../../state/departure";
import { useCurrentLibrary } from "../libraries/LibraryMenu";
import { Modal } from "../../components/Feedback";
import { Cover, type PreviewCover } from "../../components/Cover";
import {
  displayDate,
  displaySize,
  formatLabels,
  statusLabels,
} from "../../components/displays";
import { ConfirmDialog, errorMessage } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import { Rating } from "../../components/Rating";
import {
  commands,
  toIpcError,
  type EditionId,
  type TagDto,
  type WorkDetail,
  type WorkNotesDto,
  type WorkId,
  type WorkTagDto,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import type { LibraryStore } from "../../state/libraryStore";
import { useResource } from "../../state/useResource";
import { SuggestionTags } from "../suggestions/SuggestionTags";
import {
  decideSuggestions,
  useSuggestionAction,
} from "../suggestions/suggestionActions";
import { SeriesNameInput } from "../library/BatchActions";
import { EditWorkTag } from "./EditWorkTag";
import {
  focusNoteCancel,
  limitNote,
  writeNote,
  type NoteSession,
} from "./NoteRecovery";
import { TagEditor } from "./TagEditor";
import { addOne, type Addition } from "./tagAddition";
import { namespaces, tagNames } from "./tagNames";

type Edit = (detail: WorkDetail) => WorkDetail;

export function DetailPage({
  workId,
  noteSession,
  close,
  onFilterTag,
  onFilterSeries,
  onChanged,
  openViewer,
  refresh,
  suggestionsRevision,
  readingVisible = true,
  refreshSuggestions,
  store,
  preview,
  onAdsChanged,
}: {
  onAdsChanged?: (id: EditionId, pages: number[]) => void;
  workId: WorkId;
  noteSession: NoteSession;
  close: () => void;
  onFilterSeries: (series: { seriesId: number; name: string }) => void;
  onFilterTag: (tag: TagDto) => void;
  onChanged: (id: WorkId) => void;
  openViewer?: (id: EditionId, title: string, startPage?: number) => void;
  refresh: number;
  suggestionsRevision: number;
  readingVisible?: boolean;
  refreshSuggestions: () => void;
  store: LibraryStore;
  preview?: PreviewCover;
}) {
  const [preloadSeconds] = usePreloadSeconds();
  const { report } = useFeedback();
  const lastDetail = useRef<WorkDetail | undefined>(undefined);
  const load = useCallback(async () => {
    // 刷新或重开详情时，读取发出后才收到的保存回执优先于那次读取。
    const queue = noteSession.saves.get(workId);
    const before = queue?.confirmed;
    const detail = await commands
      .workGet({ workId })
      .catch((failure: unknown) => {
        // 候选写入也会触发 libraryChanged。临时刷新失败不能卸载正在编辑的笔记。
        const prior = lastDetail.current;
        const error = toIpcError(failure);
        if (
          prior?.card.id !== workId ||
          ["permission_denied", "cancelled", "not_found"].includes(error.code)
        )
          throw failure;
        report(error);
        return prior;
      });
    const after = queue?.confirmed;
    return after && after !== before ? { ...detail, ...after } : detail;
  }, [workId, report, noteSession]);
  const resource = useResource(load, refresh);
  useLayoutEffect(() => {
    lastDetail.current = resource.value;
  }, [resource.value]);
  const { update } = resource;
  const saveNotes = useCallback(
    (saved: WorkNotesDto) =>
      update((current) =>
        current.card.id === workId ? { ...current, ...saved } : current,
      ),
    [update, workId],
  );
  const reading = useReadingTags(
    workId,
    readingVisible,
    refresh + suggestionsRevision,
  );
  const suggestions = reading.snapshot?.suggestions;
  const refs = useResource(
    useCallback(() => commands.metadataRefsList({ workId }), [workId]),
    suggestionsRevision,
  );
  const suggestionAction = useSuggestionAction();
  const [optimistic, setOptimistic] = useState<{ edit: Edit }>();
  const { guard, onOutsidePress, invalidatePending } = useWorkTagInputGuard();
  const [editing, setEditing] = useState<TagDto>();
  const [confirmTag, setConfirmTag] = useState<WorkTagDto>();
  const [removalIntent, setRemovalIntent] = useState<string>();
  const currentWork =
    resource.value?.card.id === workId ? resource.value : undefined;
  const base = currentWork && {
    ...currentWork,
    tags: reading.formal(currentWork.tags),
  };
  const detail = base && (optimistic?.edit(base) ?? base);
  const tagBusy = !!optimistic || !!reading.pending || suggestionAction.busy;
  const card = detail?.card;
  const primary = detail?.editions.find(
    (edition) => edition.id === card?.primaryEditionId,
  );
  const [selected, select] = useState<EditionId>();
  const current = detail?.editions.find((e) => e.id === selected) ?? primary;
  const trash = useEditionTrash((id) => {
    const remaining = detail?.editions.find((edition) => edition.id !== id);
    if (!remaining) {
      close();
      return;
    }
    select(remaining.id);
    resource.reload();
    onChanged(workId);
  });
  const [ads, setAds] = useState(
    new Map<EditionId, Set<number> | (() => void)>(),
  );
  const currentAds = current && ads.get(current.id);
  const updateAds = useCallback(
    (id: EditionId, result: number[] | (() => void)) =>
      setAds((old) =>
        new Map(old).set(
          id,
          typeof result === "function" ? result : new Set(result),
        ),
      ),
    [],
  );
  const groups = namespaces
    .map((namespace) => ({
      namespace,
      tags:
        detail?.tags.filter((entry) => entry.tag.namespace === namespace) ?? [],
    }))
    .filter(({ tags }) => tags.length > 0);
  const lastTag = groups.at(-1)?.tags.at(-1);
  // 阅读标签会重建对象。只允许同一作品、同一轮数据和同一末项延续退格。
  const lastKey =
    lastTag && !tagBusy
      ? JSON.stringify([
          workId,
          refresh,
          suggestionsRevision,
          lastTag.tag.id,
          lastTag.tag.namespace,
          lastTag.tag.name,
          lastTag.source,
          lastTag.confirmed,
        ])
      : undefined;
  if (removalIntent && removalIntent !== lastKey) setRemovalIntent(undefined);
  const highlightedTag =
    removalIntent && removalIntent === lastKey ? lastTag?.tag.id : undefined;

  function decideSuggestion(id: number, accept: boolean) {
    void suggestionAction.run(
      () => decideSuggestions([id], accept),
      1,
      (_complete, count) => {
        reading.invalidate();
        refreshSuggestions();
        if (accept && count > 0) {
          resource.reload();
          onChanged(workId);
        }
      },
    );
  }

  function backspaceTag() {
    if (!lastTag || !lastKey) return;
    if (highlightedTag === lastTag.tag.id) {
      setRemovalIntent(undefined);
      requestTagRemoval(lastTag);
    } else {
      setRemovalIntent(lastKey);
      document
        .getElementById("detail-tag-" + lastTag.tag.id)
        ?.scrollIntoView?.({ block: "nearest" });
    }
  }

  async function mutate(
    edit: Edit,
    save: () => Promise<Edit>,
    changesTags = false,
    onFailure = report,
  ): Promise<boolean> {
    if (optimistic) return false;
    setOptimistic({ edit });
    try {
      const apply = await save();
      resource.update(apply);
      if (changesTags) reading.invalidate();
      onChanged(workId);
      resource.reload();
      return true;
    } catch (error) {
      onFailure(error);
      return false;
    } finally {
      setOptimistic(undefined);
    }
  }

  function rate(rating: number | null) {
    const edit: Edit = (current) => ({
      ...current,
      card: { ...current.card, rating },
      ratingSource: rating === null ? null : "manual",
    });
    void mutate(edit, async () => {
      await commands.workSetRating({ workId, rating });
      return edit;
    });
  }

  function saveSeries(name: string, ordinal: number | null) {
    return mutate(
      (current) => current,
      async () => {
        const saved = await commands.workSetSeries({ workId, name, ordinal });
        return (current) => ({
          ...current,
          series: [
            ...current.series.filter(
              (item) => item.seriesId !== saved.seriesId,
            ),
            saved,
          ],
        });
      },
    );
  }

  function removeSeries(seriesId: number) {
    const remove: Edit = (current) => ({
      ...current,
      series: current.series.filter((item) => item.seriesId !== seriesId),
    });
    void mutate(remove, async () => {
      await commands.workRemoveSeries({ workId, seriesId });
      return remove;
    });
  }

  function addTag(choice: Addition, onFailure: (error: unknown) => void) {
    const { namespace, name } = choice.tag;
    const pending: WorkTagDto = {
      tag: {
        id: choice.kind === "existing" ? choice.tag.tagId : -1,
        namespace,
        name,
        workCount: 1,
      },
      source: "manual",
      confirmed: true,
      confidence: 1,
    };
    const withTag =
      (tag: WorkTagDto): Edit =>
      (current) => ({
        ...current,
        tags: [
          ...current.tags.filter((entry) => entry.tag.id !== tag.tag.id),
          tag,
        ],
      });
    return mutate(
      withTag(pending),
      async () => withTag(await addOne(workId, choice)),
      true,
      onFailure,
    );
  }

  function requestTagRemoval(entry: WorkTagDto) {
    if (entry.source === "manual") removeTag(entry);
    else setConfirmTag(entry);
  }

  function removeTag(entry: WorkTagDto) {
    setConfirmTag(undefined);
    const tagId = entry.tag.id;
    const edit: Edit = (current) => ({
      ...current,
      tags: current.tags.filter((item) => item.tag.id !== tagId),
    });
    void mutate(
      edit,
      async () => {
        await commands.workRemoveTag({ workId, tagId });
        return edit;
      },
      true,
    );
  }

  return (
    <section
      className="content-page detail-page"
      aria-label="作品详情"
      {...guard}
    >
      {trash.dialog}
      <header className="page-heading">
        <button
          className="icon-action detail-back"
          type="button"
          title="返回"
          aria-label="返回"
          onClick={close}
        >
          <Icon name="previous" width="24" height="24" />
        </button>
        <h2>作品详情</h2>
        <DetailMore
          key={`${workId}-${current?.id}-${readingVisible}`}
          items={[
            {
              label: "在资源管理器中显示",
              disabled: current?.status !== "ok",
              run: () => {
                if (current?.status === "ok")
                  void commands
                    .editionReveal({ editionId: current.id })
                    .catch(report);
              },
            },
            {
              label: "移到回收站",
              separator: true,
              disabledReason: !current
                ? "版本不可用"
                : current.status !== "ok"
                  ? statusLabels[current.status]
                  : undefined,
              run: () => {
                if (current?.status === "ok" && card)
                  trash.request(
                    current.id,
                    `${card.title}（${current.relPath}）`,
                  );
              },
            },
          ]}
        />
      </header>
      {detail && card ? (
        <div className="detail-body">
          <div className="detail-overview">
            <Cover card={card} store={store} preview={preview} large />
            <div className="overview-copy">
              <h3>
                <GlossTitle text={card.title} />
              </h3>
              <Rating
                value={card.rating}
                fromFolder={detail.ratingSource === "folder"}
                disabled={!!optimistic}
                onChange={rate}
              />
              <dl className="metadata">
                {(["author", "circle", "ip", "language"] as const).map((ns) => {
                  const label = ns === "ip" ? "原作" : tagNames[ns];
                  const confirmed =
                    detail.tags.filter((entry) => entry.tag.namespace === ns) ??
                    [];
                  return (
                    <div key={ns} style={{ display: "contents" }}>
                      <dt>{label}</dt>
                      <dd className="detail-meta-tags" data-namespace={ns}>
                        {!confirmed.length ? (
                          <span className="muted">—</span>
                        ) : (
                          confirmed.map((entry) => (
                            <button
                              key={entry.tag.id}
                              type="button"
                              className="tag tag-readonly"
                              onClick={() => onFilterTag(entry.tag)}
                            >
                              {entry.tag.name}
                            </button>
                          ))
                        )}
                      </dd>
                    </div>
                  );
                })}
                <dt>页数</dt>
                <dd>{card.pageCount}</dd>
                <dt>格式</dt>
                <dd>{formatLabels[card.format]}</dd>
                <dt>大小</dt>
                <dd>{primary ? displaySize(primary.sizeBytes) : "—"}</dd>
                <dt>加入时间</dt>
                <dd>{displayDate(card.addedAt)}</dd>
                <dt>上次阅读</dt>
                <dd>{displayDate(card.lastReadAt)}</dd>
              </dl>
              {openViewer && (
                <button
                  type="button"
                  className="primary"
                  disabled={card.status !== "ok"}
                  onClick={() => openViewer(card.primaryEditionId, card.title)}
                >
                  打开 <Icon name="arrow" />
                </button>
              )}
              {card.status === "offline" && <p className="muted">请接上硬盘</p>}
              {card.status !== "offline" && card.status !== "ok" && (
                <p className="muted">{statusLabels[card.status]}</p>
              )}
              <section className="detail-section">
                <h3>Tag</h3>
                {refs.value?.length ? (
                  <p className="muted">
                    {refs.value
                      .map(
                        (r) => providerName(r.provider) + " #" + r.externalId,
                      )
                      .join(" · ")}
                  </p>
                ) : null}
                <OnlineLookup
                  key={workId}
                  ids={[workId]}
                  changed={() => {
                    refreshSuggestions();
                    resource.reload();
                    refs.reload();
                  }}
                />
                <div className="detail-tags">
                  {groups.map(({ namespace, tags }) => (
                    <div key={namespace} className="tag-group" data-tag-actions>
                      <h4>{tagNames[namespace]}</h4>
                      <ul>
                        {tags.map((entry) => (
                          <TagChip
                            key={entry.tag.id}
                            variant="removable"
                            kind="work"
                            tagId={entry.tag.id}
                            workCount={entry.tag.workCount}
                            label={entry.tag.name}
                            highlighted={highlightedTag === entry.tag.id}
                            automatic={entry.source !== "manual"}
                            busy={tagBusy}
                            onActivate={() => onFilterTag(entry.tag)}
                            onEdit={
                              currentWork?.tags.some(
                                ({ tag }) =>
                                  tag.id === entry.tag.id &&
                                  tag.name === entry.tag.name &&
                                  tag.namespace === entry.tag.namespace &&
                                  tag.name !== "[路径已隐藏]",
                              )
                                ? () => setEditing(entry.tag)
                                : undefined
                            }
                            onRemove={() => requestTagRemoval(entry)}
                          />
                        ))}
                      </ul>
                    </div>
                  ))}
                  {!!suggestions?.length && (
                    <div className="tag-group">
                      <h4>待选</h4>
                      <SuggestionTags
                        items={suggestions}
                        busy={tagBusy}
                        decide={decideSuggestion}
                      />
                    </div>
                  )}
                </div>
                <TagEditor
                  invalidatePress={invalidatePending}
                  target={workId}
                  disabled={tagBusy}
                  add={addTag}
                  onEmptyBackspace={backspaceTag}
                  onResetBackspace={() => setRemovalIntent(undefined)}
                />
                {readingVisible && (
                  <ReadingTagsPanel
                    reading={reading}
                    onOutsidePress={onOutsidePress}
                    disabled={tagBusy}
                  />
                )}
                <span className="visually-hidden" role="status">
                  {highlightedTag === lastTag?.tag.id &&
                    lastTag &&
                    "再按一次退格键删除「" + lastTag.tag.name + "」"}
                </span>
              </section>
            </div>
          </div>
          <WorkNotes
            key={card.id}
            detail={detail}
            onSaved={saveNotes}
            session={noteSession}
          />
          {detail.editions.map((e) => (
            <HiddenAds
              allowRemoval={e.status === "ok"}
              key={e.id}
              editionId={e.id}
              rev={
                e.id === card.primaryEditionId
                  ? card.coverRev
                  : e.addedAt.toString(16)
              }
              onLoad={updateAds}
              onChange={onAdsChanged}
            />
          ))}
          {detail.editions.length > 1 && (
            <section className="detail-section">
              <h3>
                版本 <span className="muted">{detail.editions.length}</span>
              </h3>
              <ul className="detail-entries detail-editions">
                {detail.editions.map((edition) => (
                  <li key={edition.id}>
                    <span>{edition.relPath}</span>
                    <span className={"status-" + edition.status}>
                      {statusLabels[edition.status]}
                    </span>
                    <code>{edition.fingerprint?.slice(0, 8) ?? "—"}</code>
                  </li>
                ))}
              </ul>
            </section>
          )}
          {openViewer && current && (
            <section className="detail-section browse-pages">
              <h3>翻看</h3>
              {detail.editions.length > 1 && (
                <select
                  aria-label="翻看版本"
                  value={current.id}
                  onChange={(e) => select(Number(e.currentTarget.value))}
                >
                  {detail.editions.map((e) => (
                    <option key={e.id} value={e.id}>
                      {e.relPath}
                    </option>
                  ))}
                </select>
              )}
              {current.status !== "ok" ? (
                <p className="muted">该版本暂时无法翻看</p>
              ) : typeof currentAds === "function" ? (
                <button type="button" onClick={currentAds}>
                  重试读取广告页
                </button>
              ) : !currentAds ? (
                <p role="status">正在读取广告页…</p>
              ) : (
                <EditionPages
                  key={current.id}
                  id={current.id}
                  mode="detail"
                  preloadSeconds={preloadSeconds}
                  refresh={refresh}
                  preview={preview}
                  ads={currentAds}
                  open={(page) => {
                    // 与阅读器跳到已隐藏的广告页保持一致。
                    if (currentAds.has(page))
                      writeUiPref("reader.showAds", "true");
                    openViewer(current.id, card.title, page);
                  }}
                />
              )}
            </section>
          )}
          <section className="detail-section">
            <h3>文件夹</h3>
            {detail.folderPath.length ? (
              <ol className="breadcrumbs" aria-label="相对文件夹路径">
                {detail.folderPath.map((segment, index) => (
                  <li key={index}>{segment}</li>
                ))}
              </ol>
            ) : (
              <p className="muted">根目录</p>
            )}
          </section>
          <section className="detail-section">
            <h3>系列</h3>
            {detail.series.length ? (
              <ul className="detail-entries">
                {detail.series.map((series) => (
                  <li key={series.seriesId}>
                    <button
                      type="button"
                      className="library-link"
                      onClick={() => onFilterSeries(series)}
                    >
                      {series.name}
                    </button>
                    <input
                      className="series-ordinal"
                      type="number"
                      min="0"
                      step="any"
                      aria-label={"卷号 " + series.name}
                      placeholder="卷号"
                      disabled={!!optimistic}
                      key={series.ordinal}
                      defaultValue={series.ordinal ?? ""}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") {
                          event.preventDefault();
                          event.currentTarget.blur();
                        }
                      }}
                      onBlur={(event) => {
                        const input = event.currentTarget;
                        const ordinal =
                          input.value === "" ? null : input.valueAsNumber;
                        if (
                          !input.validity.valid ||
                          (ordinal !== null && ordinal <= 0)
                        ) {
                          input.value = String(series.ordinal ?? "");
                          return;
                        }
                        if (ordinal !== series.ordinal)
                          void saveSeries(series.name, ordinal).then((ok) => {
                            if (!ok) input.value = String(series.ordinal ?? "");
                          });
                      }}
                    />
                    <button
                      type="button"
                      disabled={!!optimistic}
                      aria-label={"移出系列 " + series.name}
                      onClick={() => removeSeries(series.seriesId)}
                    >
                      移出
                    </button>
                  </li>
                ))}
              </ul>
            ) : (
              <p className="muted">未归入系列</p>
            )}
            <JoinSeries key={workId} busy={!!optimistic} save={saveSeries} />
          </section>
        </div>
      ) : (
        <p className="loading" role="status">
          {resource.error ? errorMessage(resource.error) : "正在读取作品详情…"}
        </p>
      )}
      <div style={{ display: "contents" }} data-tag-actions>
        {editing && (
          <EditWorkTag
            tag={editing}
            refresh={() => {
              reading.invalidate();
              resource.reload();
              refreshSuggestions();
              onChanged(workId);
            }}
            close={() => setEditing(undefined)}
          />
        )}
        {confirmTag && (
          <ConfirmDialog
            title={"删除 Tag「" + confirmTag.tag.name + "」"}
            message="删除后，以后不会再自动加回此 Tag。"
            action="删除 Tag"
            onCancel={() => setConfirmTag(undefined)}
            onConfirm={() => removeTag(confirmTag)}
          />
        )}
      </div>
    </section>
  );
}

// 菜单和它的触发按钮一起绑定在当前作品、版本和前台状态上。
function DetailMore({ items }: { items: MenuItem[] }) {
  const [menu, setMenu] = useState<MenuAnchor>();
  return (
    <>
      <button
        className="icon-action detail-more"
        title="更多"
        type="button"
        aria-label="更多"
        aria-haspopup="menu"
        aria-expanded={!!menu}
        onClick={({ currentTarget }) =>
          setMenu(menu ? undefined : buttonAnchor(currentTarget))
        }
      >
        <Icon name="moreVertical" />
      </button>
      {menu && (
        <ContextMenu
          dismissOnly
          anchor={menu}
          label="作品操作"
          items={items}
          onClose={() => setMenu(undefined)}
        />
      )}
    </>
  );
}

function WorkNotes({
  detail,
  onSaved,
  session,
}: {
  detail: WorkDetail;
  onSaved: (saved: WorkNotesDto) => void;
  session: NoteSession;
}) {
  const notesSaves = session.saves;
  const { report } = useFeedback();
  const [draft, setDraft] = useState<string>();
  const [saving, setSaving] = useState(false);
  const [canDiscard, setCanDiscard] = useState(false);
  const [discarding, setDiscarding] = useState(false);
  const library = useCurrentLibrary();
  const [asking, setAsking] = useState(false);
  type Decision = "save" | "cancel" | "discard";
  const choice = useRef<((value: Decision) => void) | undefined>(undefined);
  const tabbing = useRef(false);
  const workId = detail.card.id;
  const title = detail.card.title;
  const saved = detail.notes ?? "";
  const text = draft ?? saved;
  const dirty = text !== saved;
  // 离开检查和保存可在 React 提交界面更新前连续执行，必须同步看到最新输入和实际回执。
  const confirmed = useRef(saved);
  const edited = useRef<string | undefined>(undefined);
  const failed = useRef<string | undefined>(undefined);
  const pending = useRef<string | undefined>(undefined);

  function edit(value?: string) {
    edited.current = value;
    setDraft(value);
    if (value === undefined) {
      failed.current = undefined;
      setCanDiscard(false);
    }
  }

  function change(value: string) {
    // 写入未结束时，即便改回当前原文也不能忘记这次编辑。
    edit(
      value === confirmed.current && !notesSaves.get(workId)?.task
        ? undefined
        : value,
    );
  }

  useLayoutEffect(() => {
    confirmed.current = saved;
    if (edited.current === saved && !notesSaves.get(workId)?.task) edit();
  }, [saved, workId, notesSaves]);
  const keepLatest = useEffectEvent((target?: string) => {
    // 作品在编辑期间被移除等异常卸载也不能丢下比队尾更新的输入。
    const text = edited.current;
    if (text !== undefined && text !== (target ?? confirmed.current))
      session.keep({ workId, title, text });
  });
  useLayoutEffect(() => {
    const queue = notesSaves.get(workId) ?? {};
    notesSaves.set(workId, queue);
    queue.receive = (result, retry) => {
      if (result) {
        confirmed.current = result.notes ?? "";
        onSaved(result);
      } else if (edited.current === confirmed.current) {
        // 直到整条队列结束，才能认定与中间回执相同的稿件不再需要保留。
        edit();
      } else if (retry !== undefined) {
        // 旧页失败不能遮住重开后的新编辑。空串表示用户明确要求清空。
        const latest = edited.current ?? retry;
        if (latest !== confirmed.current) {
          edit(latest);
          failed.current = retry;
          setCanDiscard(true);
        }
      }
    };
    const recovered = session.take(workId);
    if (recovered !== undefined && recovered !== queue.target)
      queue.receive(undefined, recovered);
    return () => {
      queue.receive = undefined;
      keepLatest(queue.target);
      if (!queue.task) notesSaves.delete(workId);
    };
  }, [workId, onSaved, notesSaves, session]);

  function unsaved() {
    const value = edited.current;
    return (
      value !== undefined &&
      value !== (notesSaves.get(workId)?.target ?? confirmed.current)
    );
  }

  function answer(value: Decision) {
    setAsking(false);
    choice.current?.(value);
    choice.current = undefined;
  }
  const needsRetry = () =>
    failed.current !== undefined && edited.current === failed.current;
  useLayoutEffect(() => () => choice.current?.("cancel"), []);
  const exitLocked = useNoteDeparture({
    pending: unsaved,
    needsRetry,
    confirm: async () => {
      if (discarding || choice.current) return false;
      const decision = await new Promise<Decision>((resolve) => {
        choice.current = resolve;
        setAsking(true);
      });
      if (decision === "save") await save(true);
      if (decision === "discard" && needsRetry()) edit();
      return decision !== "cancel";
    },
    save: () => save(true),
    discard: () => {
      // 管理页完成后可能在 React 下一次渲染前就跳转，不能再次保存刚放弃的内容。
      edit();
    },
    report,
  });

  async function save(propagate = false) {
    // 放弃确认框会移走焦点，不能因这次失焦或此时收到的退出请求补写草稿。
    if (discarding) {
      if (propagate) throw departureFailure("请先确认是否放弃笔记草稿");
      return;
    }
    const value = edited.current;
    const queue = notesSaves.get(workId);
    if (!queue || value === undefined || !session.current()) return;
    if (!unsaved()) {
      if (propagate) await queue.task;
      return;
    }
    // 保存期间再次失焦或按快捷键时，只排队最后一次请求。
    if (pending.current !== undefined) {
      queue.target = value;
      pending.current = value;
      if (propagate) await queue.task;
      return;
    }
    pending.current = value;
    setSaving(true);
    try {
      await writeNote(session, { workId, title, text: value }, async (send) => {
        while (pending.current !== undefined && session.current()) {
          const submitted: string = pending.current;
          await send(submitted);
          if (pending.current === submitted) {
            if (edited.current === submitted) edit();
            break;
          }
        }
      });
    } catch (error) {
      if (propagate) throw error;
      if (session.current()) report(error);
    } finally {
      pending.current = undefined;
      setSaving(false);
    }
  }

  return (
    <section className="detail-section detail-notes">
      {discarding && (
        <ConfirmDialog
          title="放弃未保存的笔记？"
          message="将恢复本作已保存的内容，当前草稿会被删除。"
          action="放弃"
          onCancel={() => setDiscarding(false)}
          onConfirm={() => {
            setDiscarding(false);
            edit();
          }}
        />
      )}
      {asking && (
        <Modal
          title="保存作品笔记？"
          className="confirm-dialog"
          onClose={() => answer("cancel")}
        >
          <h2>保存作品笔记？</h2>
          <p>
            「{library?.appearance.displayName ?? "当前资料库"}」中《
            {detail.card.title}》的笔记尚未保存。
            {text === "" && "保存将清空本作笔记。"}
          </p>
          <div className="dialog-actions">
            <button
              type="button"
              className="primary"
              onClick={() => answer("save")}
            >
              保存
            </button>
            <button
              type="button"
              className="danger"
              onClick={() => answer("discard")}
            >
              放弃
            </button>
            <button
              type="button"
              ref={focusNoteCancel}
              onClick={() => answer("cancel")}
            >
              取消
            </button>
          </div>
        </Modal>
      )}
      <header>
        <h3>感想与笔记</h3>
        <span className="muted" role="status">
          {saving
            ? "正在保存…"
            : dirty
              ? "未保存"
              : detail.notesUpdatedAt != null
                ? "更新于 " + displayDate(detail.notesUpdatedAt)
                : ""}
        </span>
        <div
          className="detail-notes-actions"
          onMouseDown={(event) => event.preventDefault()}
        >
          {canDiscard && dirty && (
            <button
              type="button"
              disabled={saving || exitLocked}
              onClick={() => setDiscarding(true)}
            >
              放弃草稿
            </button>
          )}
          <button
            type="button"
            className="icon-action"
            title="保存笔记（Ctrl + Enter）"
            aria-label="保存"
            disabled={!dirty || saving || exitLocked}
            onClick={() => {
              if (!departing()) void save();
            }}
          >
            <Icon name="save" />
          </button>
          {(saved || text) && (
            <button
              type="button"
              className="icon-action"
              title="清空笔记"
              aria-label="清空"
              disabled={saving || exitLocked}
              onClick={() => {
                if (departing()) return;
                change("");
                void save();
              }}
            >
              <Icon name="eraser" />
            </button>
          )}
        </div>
      </header>
      <textarea
        aria-label="作品感想与笔记"
        placeholder="写下对这部作品的评价或感想…"
        rows={4}
        readOnly={exitLocked || discarding || (saving && departing())}
        value={text}
        onChange={(event) => {
          if (departing() || discarding) return;
          change(limitNote(event.target.value));
        }}
        onBlur={(event) => {
          // 保持普通失焦自动保存，允许 Tab 连续导航到左上角再作选择。
          const viaTab = tabbing.current;
          tabbing.current = false;
          if (
            viaTab ||
            asking ||
            needsRetry() ||
            departing() ||
            (event.relatedTarget instanceof Element &&
              event.relatedTarget.closest("[data-library-trigger]"))
          )
            return;
          void save();
        }}
        onKeyDown={(event) => {
          tabbing.current = event.key === "Tab";
          if (
            event.key === "Enter" &&
            (event.ctrlKey || event.metaKey) &&
            !event.nativeEvent.isComposing
          ) {
            event.preventDefault();
            void save();
          }
        }}
      />
    </section>
  );
}

function JoinSeries({
  busy,
  save,
}: {
  busy: boolean;
  save: (name: string, ordinal: number | null) => Promise<boolean>;
}) {
  const [name, setName] = useState("");
  const [volume, setVolume] = useState("");
  const ordinal = volume === "" ? null : Number(volume);
  return (
    <form
      aria-label="加入系列"
      className="join-series"
      onSubmit={(event) => {
        event.preventDefault();
        void save(name.trim(), ordinal).then((ok) => {
          if (ok) {
            setName("");
            setVolume("");
          }
        });
      }}
    >
      <SeriesNameInput name={name} change={setName} disabled={busy} />
      <input
        className="series-ordinal"
        type="number"
        step="any"
        min="0"
        aria-label="可选卷号"
        placeholder="卷号"
        disabled={busy}
        value={volume}
        onChange={(event) => setVolume(event.target.value)}
      />
      <button
        disabled={busy || !name.trim() || (ordinal !== null && ordinal <= 0)}
      >
        加入
      </button>
    </form>
  );
}
