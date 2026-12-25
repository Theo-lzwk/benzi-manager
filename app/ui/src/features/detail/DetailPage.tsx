import { ContextMenu, type MenuAnchor } from "../../components/ContextMenu";
import { useEditionTrash } from "../library/WorkMenu";
import { TagChip } from "../../components/TagChip";
import { usePreloadSeconds, writeUiPref } from "../../state/uiPrefs";
import { EditionPages } from "../../components/EditionPages";
import { HiddenAds } from "../ads/Ads";
import { OnlineLookup, providerName } from "../tags/OnlineLookup";
import { GlossTitle } from "../../components/GlossTitle";
import { useCallback, useRef, useState } from "react";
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
  type EditionId,
  type TagDto,
  type TagId,
  type TagNamespace,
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
import { TagEditor } from "./TagEditor";
import { namespaces, normalizeTag, tagNames } from "./tagNames";

type Edit = (detail: WorkDetail) => WorkDetail;

export function DetailPage({
  workId,
  close,
  onFilterTag,
  onFilterSeries,
  onChanged,
  openViewer,
  refresh,
  suggestionsRevision,
  refreshSuggestions,
  store,
  preview,
  onAdsChanged,
}: {
  onAdsChanged?: (id: EditionId, pages: number[]) => void;
  workId: WorkId;
  close: () => void;
  onFilterSeries: (series: { seriesId: number; name: string }) => void;
  onFilterTag: (tag: TagDto) => void;
  onChanged: (id: WorkId) => void;
  openViewer?: (id: EditionId, title: string, startPage?: number) => void;
  refresh: number;
  suggestionsRevision: number;
  refreshSuggestions: () => void;
  store: LibraryStore;
  preview?: PreviewCover;
}) {
  const [preloadSeconds] = usePreloadSeconds();
  const { report } = useFeedback();
  const load = useCallback(() => commands.workGet({ workId }), [workId]);
  const resource = useResource(load, refresh);
  const loadSuggestions = useCallback(
    () => commands.suggestionsForWork({ workId }),
    [workId],
  );
  const suggestions = useResource(loadSuggestions, suggestionsRevision);
  const refs = useResource(
    useCallback(() => commands.metadataRefsList({ workId }), [workId]),
    suggestionsRevision,
  );
  const suggestionAction = useSuggestionAction();
  const [optimistic, setOptimistic] = useState<{ edit: Edit }>();
  const [confirmTag, setConfirmTag] = useState<WorkTagDto>();
  const [highlightedTag, setHighlightedTag] = useState<TagId>();
  const detail =
    resource.value && (optimistic?.edit(resource.value) ?? resource.value);
  const card = detail?.card;
  const primary = detail?.editions.find(
    (edition) => edition.id === card?.primaryEditionId,
  );
  const [menu, setMenu] = useState<MenuAnchor>();
  const closeMenu = useCallback(() => setMenu(undefined), []);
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

  function decideSuggestion(id: number, accept: boolean) {
    void suggestionAction.run(
      () => decideSuggestions([id], accept),
      1,
      (complete, count) => {
        if (complete)
          suggestions.update((items) => items.filter((item) => item.id !== id));
        refreshSuggestions();
        if (accept && count > 0) {
          resource.reload();
          onChanged(workId);
        }
      },
    );
  }

  function backspaceTag() {
    if (!lastTag || optimistic) return;
    if (highlightedTag === lastTag.tag.id) {
      setHighlightedTag(undefined);
      requestTagRemoval(lastTag);
    } else {
      setHighlightedTag(lastTag.tag.id);
      document
        .getElementById("detail-tag-" + lastTag.tag.id)
        ?.scrollIntoView?.({ block: "nearest" });
    }
  }

  async function mutate(
    edit: Edit,
    save: () => Promise<Edit>,
  ): Promise<boolean> {
    if (optimistic) return false;
    setOptimistic({ edit });
    try {
      resource.update(await save());
      onChanged(workId);
      resource.reload();
      return true;
    } catch (error) {
      report(error);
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

  function addTag(namespace: TagNamespace, name: string) {
    const match = (entry: WorkTagDto) =>
      entry.tag.namespace === namespace &&
      normalizeTag(entry.tag.name) === normalizeTag(name);
    const pending: WorkTagDto = {
      tag: { id: -1, namespace, name, workCount: 1 },
      source: "manual",
      confirmed: true,
      confidence: 1,
    };
    const withTag =
      (tag: WorkTagDto): Edit =>
      (current) => ({
        ...current,
        tags: [
          ...current.tags.filter(
            (entry) => !match(entry) && entry.tag.id !== tag.tag.id,
          ),
          tag,
        ],
      });
    return mutate(withTag(pending), async () =>
      withTag(await commands.workAddTag({ workId, namespace, name })),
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
    void mutate(edit, async () => {
      await commands.workRemoveTag({ workId, tagId });
      return edit;
    });
  }

  return (
    <section className="content-page detail-page" aria-label="作品详情">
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
        <button
          className="icon-action detail-more"
          title="更多"
          type="button"
          aria-label="更多"
          aria-haspopup="menu"
          aria-expanded={!!menu}
          onClick={({ currentTarget }) => {
            const { left, bottom } = currentTarget.getBoundingClientRect();
            setMenu({ x: left, y: bottom, trigger: currentTarget });
          }}
        >
          <Icon name="moreVertical" />
        </button>
        {menu && (
          <ContextMenu
            anchor={menu}
            label="作品操作"
            onClose={closeMenu}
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
        )}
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
                  const pending =
                    suggestions.value?.filter(
                      (item) => item.namespace === ns,
                    ) ?? [];
                  return (
                    <div key={ns} style={{ display: "contents" }}>
                      <dt>{label}</dt>
                      <dd className="detail-meta-tags">
                        {!confirmed.length && !pending.length ? (
                          <span className="muted">—</span>
                        ) : (
                          <>
                            {confirmed.map((entry) => (
                              <button
                                key={entry.tag.id}
                                type="button"
                                className="tag tag-readonly"
                                onClick={() => onFilterTag(entry.tag)}
                              >
                                {entry.tag.name}
                              </button>
                            ))}
                            {pending.map((item) => (
                              <ul
                                key={item.id}
                                className="suggestion-tags inline-suggestion"
                              >
                                <TagChip
                                  variant="pending"
                                  name={item.name}
                                  label={item.name}
                                  summary={false}
                                  lowConfidence={item.confidence < 0.7}
                                  busy={suggestionAction.busy || !!optimistic}
                                  onDecide={(accept) =>
                                    decideSuggestion(item.id, accept)
                                  }
                                />
                              </ul>
                            ))}
                          </>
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
                <h3>标签</h3>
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
                    <div key={namespace} className="tag-group">
                      <h4>{tagNames[namespace]}</h4>
                      <ul>
                        {tags.map((entry) => (
                          <TagChip
                            key={entry.tag.id}
                            variant="removable"
                            kind="work"
                            tagId={entry.tag.id}
                            label={entry.tag.name}
                            highlighted={highlightedTag === entry.tag.id}
                            automatic={entry.source !== "manual"}
                            busy={!!optimistic}
                            onActivate={() => onFilterTag(entry.tag)}
                            onRemove={() => requestTagRemoval(entry)}
                          />
                        ))}
                      </ul>
                    </div>
                  ))}
                </div>
                <TagEditor
                  disabled={!!optimistic}
                  add={addTag}
                  onEmptyBackspace={backspaceTag}
                  onResetBackspace={() => setHighlightedTag(undefined)}
                />
                <span className="visually-hidden" role="status">
                  {highlightedTag === lastTag?.tag.id &&
                    lastTag &&
                    "再按一次退格键删除「" + lastTag.tag.name + "」"}
                </span>
              </section>
            </div>
          </div>
          {(() => {
            const metaNs = new Set<TagNamespace>([
              "author",
              "circle",
              "ip",
              "language",
            ]);
            const rest =
              suggestions.value?.filter(
                (item) => !metaNs.has(item.namespace),
              ) ?? [];
            return (
              rest.length > 0 && (
                <section className="detail-section">
                  <h3>建议</h3>
                  <SuggestionTags
                    items={rest}
                    busy={suggestionAction.busy || !!optimistic}
                    decide={decideSuggestion}
                  />
                </section>
              )
            );
          })()}
          <WorkNotes
            key={card.id}
            detail={detail}
            onSaved={(saved) =>
              resource.update((current) =>
                current.card.id === card.id
                  ? { ...current, ...saved }
                  : current,
              )
            }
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
      {confirmTag && (
        <ConfirmDialog
          title={"删除标签「" + confirmTag.tag.name + "」"}
          message="删除后，以后不会再自动加回此标签。"
          action="删除标签"
          onCancel={() => setConfirmTag(undefined)}
          onConfirm={() => removeTag(confirmTag)}
        />
      )}
    </section>
  );
}

// 同一作品可能在上一页的保存结束前被重新打开，需按请求顺序写入。
const notesSaves = new Map<WorkId, Promise<void>>();

function WorkNotes({
  detail,
  onSaved,
}: {
  detail: WorkDetail;
  onSaved: (saved: WorkNotesDto) => void;
}) {
  const { report } = useFeedback();
  const [draft, setDraft] = useState<string>();
  const [saving, setSaving] = useState(false);
  const saved = detail.notes ?? "";
  const text = draft ?? saved;
  const dirty = text !== saved;
  const pending = useRef<string | undefined>(undefined);
  if (!saving && draft !== undefined && !dirty) setDraft(undefined);

  async function save(value: string) {
    // 保存期间再次失焦或按快捷键时，只排队最后一次请求。
    if (pending.current !== undefined) {
      pending.current = value;
      return;
    }
    if (!dirty && value === saved) return;
    pending.current = value;
    setSaving(true);
    const workId = detail.card.id;
    const previous = notesSaves.get(workId);
    const run = async () => {
      try {
        if (previous) await previous;
        while (pending.current !== undefined) {
          const submitted: string = pending.current;
          const result = await commands.workSetNotes({
            workId,
            notes: submitted === "" ? null : submitted,
          });
          onSaved(result);
          if (pending.current === submitted) {
            setDraft((current) =>
              current === submitted ? undefined : current,
            );
            break;
          }
        }
      } catch (error) {
        report(error);
      } finally {
        pending.current = undefined;
        setSaving(false);
      }
    };
    const task = run();
    notesSaves.set(workId, task);
    try {
      await task;
    } finally {
      if (notesSaves.get(workId) === task) notesSaves.delete(workId);
    }
  }

  return (
    <section className="detail-section detail-notes">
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
      </header>
      <textarea
        aria-label="作品感想与笔记"
        placeholder="写下对这部作品的评价或感想…"
        rows={4}
        value={text}
        onChange={(event) => {
          // 原生 maxLength 按 UTF-16 单元计数，需与 Rust 的字符上限一致。
          const raw = event.target.value;
          const next =
            raw.length > 20_000
              ? Array.from(raw).slice(0, 20_000).join("")
              : raw;
          setDraft(next);
        }}
        onBlur={() => void save(text)}
        onKeyDown={(event) => {
          if (
            event.key === "Enter" &&
            (event.ctrlKey || event.metaKey) &&
            !event.nativeEvent.isComposing
          ) {
            event.preventDefault();
            void save(text);
          }
        }}
      />
      <div
        className="detail-notes-actions"
        onMouseDown={(event) => event.preventDefault()}
      >
        <button
          type="button"
          disabled={!dirty || saving}
          onClick={() => void save(text)}
        >
          保存
        </button>
        {(saved || text) && (
          <button
            type="button"
            disabled={saving}
            onClick={() => {
              setDraft("");
              void save("");
            }}
          >
            清空
          </button>
        )}
      </div>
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
