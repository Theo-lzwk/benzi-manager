import {
  useCallback,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { Modal } from "../../components/Feedback";
import {
  commands,
  type TagCandidate,
  type LocalMapping,
  type LocalVocabulary,
  type TagNamespace,
  type TagDto,
} from "../../ipc";
import { trackRuleWrite, type BlockWrites } from "./BlockWrites";
import { scheduleRuleRead } from "./ReadingBlockActions";
import {
  BlockManagement,
  type BlockView,
  type RawBlocks,
} from "./BlockManagement";
import { usePageState } from "../../state/pageMemory";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import { displayTagName, normalizeTag, tagNames } from "../detail/tagNames";
import { CandidateNames, candidateKey } from "./CandidateNames";

import { NameTable } from "./NameTable";
import { RuleConfirm, rulePreference } from "./RuleConfirm";
import { useTagInputGuard } from "./useTagInputGuard";
import { useTagChange } from "./useTagChange";
import { exactTag } from "./useAliasActions";
import { categories } from "./ImportRules";

export const ruleWarning =
  "仅修改本库后续阅读和导入的次级 Tag，不添加到作品，已有 Tag 保留。";

export function categoryOf(namespace: string | null) {
  return categories.find(([key]) => key === namespace)?.[0] ?? null;
}

export function Category({
  value,
  change,
  placeholder = "请选择分类",
}: {
  value: TagNamespace | null;
  change: (v: TagNamespace | null) => void;
  placeholder?: string;
}) {
  return (
    <select
      className="tag-category"
      aria-label={placeholder}
      value={value ?? ""}
      onChange={(e) => change(categoryOf(e.currentTarget.value))}
    >
      <option value="">{placeholder}</option>
      {categories.map(([key, label]) => (
        <option key={key} value={key}>
          {label}
        </option>
      ))}
    </select>
  );
}

export function TargetName({
  namespace,
  name,
  change,
}: {
  namespace: TagNamespace | null;
  name: string;
  change: (s: string) => void;
}) {
  const id = useId();
  const choices = useResource(
    useCallback(
      async () =>
        namespace
          ? {
              namespace,
              tags: await commands.tagsList({
                namespace,
                prefix: name.trim() || null,
                limit: 24,
              }),
            }
          : undefined,
      [namespace, name],
    ),
  );
  return (
    <label>
      Tag 名称
      <input
        aria-label="Tag 名称"
        list={id}
        value={name}
        placeholder="输入中文名或选择已有 Tag"
        onChange={(e) => change(e.currentTarget.value)}
      />
      <datalist id={id}>
        {choices.value?.namespace === namespace &&
          choices.value.tags.map((tag) => (
            <option key={tag.id} value={tag.name}>
              {displayTagName(tag.namespace, tag.name)} · {tag.workCount} 部
            </option>
          ))}
      </datalist>
    </label>
  );
}

// 对齐 local_metadata::mapping::key，只按第一个半角冒号分隔来源。
export function termKey(raw: string) {
  const split = raw.indexOf(":");
  const source = split < 0 ? "" : raw.slice(0, split);
  return [normalizeTag(source), normalizeTag(raw.slice(split + 1))] as const;
}

export function MappingEditor({
  target,
  draft,
  entry,
  close,
  save,
  busy,
  existing,
  inline = false,
  direct,
}: {
  target?: TagDto;
  draft?: { raw: string; change: (raw: string) => void };
  direct?: boolean;
  inline?: boolean;
  existing?: LocalVocabulary["rows"];
  entry: LocalMapping;
  close: () => void;
  save: (value: LocalMapping) => void;
  busy: boolean;
}) {
  const [namespace, setNamespace] = useState<TagNamespace | null>(
    categoryOf(entry.namespace),
  );
  const [name, setName] = useState(entry.name ?? "");
  const [input, setInput] = useState(entry.rawTag);
  const raw = draft?.raw ?? input;
  const setRaw = draft?.change ?? setInput;
  const [source, word] = termKey(raw);
  const duplicate = existing?.find((row) => {
    const [prefix, name] = termKey(row.rawTag);
    return source === prefix && word === name;
  });
  const form = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (inline)
      form.current?.querySelector("select")?.focus({ preventScroll: true });
  }, [inline]);
  const title = !target && entry.rawTag ? "修改次级 Tag" : "增加次级 Tag";
  const fields = (
    <>
      {!inline && <h2>{title}</h2>}
      <div className="tag-settings-form" ref={form} inert={inline && busy}>
        {entry.rawTag ? (
          <p>
            原词 · <strong>{raw}</strong>
            {inline && (
              <>
                {" "}
                → <strong>{name.trim() || "待选标签"}</strong>
              </>
            )}
          </p>
        ) : (
          <label>
            原词
            <input
              value={raw}
              onChange={(e) => setRaw(e.currentTarget.value)}
              placeholder="保留原有分类前缀"
            />
          </label>
        )}
        {target ? (
          <p>
            当前标签 ·{" "}
            <strong>
              {tagNames[target.namespace]} ·{" "}
              {displayTagName(target.namespace, target.name)}
            </strong>
          </p>
        ) : (
          <>
            <label>
              归入分类
              <Category value={namespace} change={setNamespace} />
            </label>
            <TargetName namespace={namespace} name={name} change={setName} />
          </>
        )}
      </div>
      {duplicate && (
        <p role="alert">
          {duplicate.status === "blocked"
            ? "这个原名称已屏蔽，请先取消屏蔽。"
            : "已有这个原名称，请在次级 Tag 表中修改。"}
        </p>
      )}
      <p className="tag-settings-hint">{ruleWarning}</p>
      <div className="dialog-actions">
        <button disabled={busy} onClick={close}>
          取消
        </button>
        <button
          className="primary"
          data-tag-direct-write={direct || undefined}
          disabled={
            busy || !!duplicate || !namespace || !raw.trim() || !name.trim()
          }
          onClick={() =>
            save({
              rawTag: raw.trim(),
              action: "map",
              name: name.trim(),
              namespace,
            })
          }
        >
          保存次级 Tag
        </button>
      </div>
    </>
  );
  return inline ? (
    fields
  ) : (
    <Modal
      title={title}
      className="tag-settings-dialog"
      onClose={() => {
        if (!busy) close();
      }}
    >
      {fields}
    </Modal>
  );
}

export function rule(rawTag: string, action: "block" | "clear"): LocalMapping {
  return { rawTag, action, name: null, namespace: null };
}

type PendingRule = {
  changes: LocalMapping[];
  action?: string;
  snapshot: LocalVocabulary;
};
// 主表核对修订会重挂展开行。跨这次重读只保留文本，不保留确认、快照或写操作。
export type RawDraft = {
  libraryUid: string;
  target: string;
  raw: string;
};

type MappingProps = {
  detail?: {
    candidate: TagCandidate;
    draft?: RawDraft;
    setDraft: (draft?: RawDraft) => void;
    openNameView: (view: "名称对照表" | "别名", query: string) => void;
    addAlias: () => void;
  };
  onFilterTag: (tag: TagDto) => void;
  changed: () => void;
};

export function LocalMappings({
  revision,
  blocks,
  writes,
  refreshSuggestions,
  ...props
}: MappingProps & {
  revision: number;
  blocks?: BlockView;
  writes: BlockWrites;
  refreshSuggestions: () => void;
}) {
  const status = useResource(commands.localImportStatus, 0, scheduleRuleRead);
  const { saving, rawRevision } = useSyncExternalStore(
    writes.subscribe,
    writes.get,
  );
  const refresh = revision + rawRevision;
  const uid = status.value?.libraryUid;
  // 从原词对照进入屏蔽管理时复用读取。
  const list = useResource(
    useCallback(async () => {
      if (!uid) return;
      const snapshot = await commands.localVocabulary({ libraryUid: uid });
      return {
        uid,
        snapshot,
        refresh,
        rawRevision,
      };
    }, [uid, refresh, rawRevision]),
  );
  const guard = useTagInputGuard();
  const data = list.value?.uid === uid ? list.value : undefined;
  const { report, reportFrom, dismissNotice } = useFeedback();
  async function save(
    pending: PendingRule,
    cancelBatchIds: number[],
    done: () => void,
  ) {
    if (!data || data.refresh !== refresh || list.error || status.error) return;
    const request = {
      libraryUid: data.uid,
      changes: pending.changes,
      revision: pending.snapshot.revision,
      cancelBatchIds,
    };
    const finish = writes.startRaw(request, data.rawRevision);
    if (!finish) return;
    try {
      await trackRuleWrite(commands.localMappingSave(request));
    } catch (error) {
      const source = finish(false, error);
      if (!source) return;
      if (reportFrom) reportFrom(error, source);
      else report(error);
      return;
    }
    const source = finish(true);
    if (!source) return;
    dismissNotice?.(source);
    refreshSuggestions();
    done();
  }
  const issue = status.error ? (
    <button onClick={status.reload}>重试读取资料库</button>
  ) : list.error ? (
    <button onClick={list.reload}>重试读取次级 Tag 表</button>
  ) : data ? null : (
    <p role="status">{uid ? "正在读取次级 Tag 表…" : "正在读取资料库…"}</p>
  );
  return (
    <section {...guard}>
      {blocks ||
      (props.detail && (status.error || list.error)) ||
      (data && !issue) ? (
        <Vocabulary
          {...props}
          key={blocks ? "blocked" : uid}
          libraryUid={uid ?? ""}
          snapshot={
            data?.snapshot ?? {
              revision: -1,
              rows: [],
              cancellableBatchIds: [],
            }
          }
          save={save}
          saving={saving}
          ready={!issue && data?.refresh === refresh}
          blocks={blocks}
          rawIssue={issue}
          rawFailed={!!status.error || !!list.error}
          revision={revision}
        />
      ) : (
        issue
      )}
    </section>
  );
}

function Vocabulary({
  libraryUid,
  snapshot,
  save,
  saving,
  ready,
  changed,
  blocks,
  rawIssue,
  rawFailed,
  revision,
  detail,
  onFilterTag,
}: MappingProps & {
  libraryUid: string;
  snapshot: LocalVocabulary;
  save: (
    pending: PendingRule,
    cancelBatchIds: number[],
    done: () => void,
  ) => Promise<void>;
  saving: boolean;
  ready: boolean;
  blocks?: BlockView;
  rawIssue: React.ReactNode;
  rawFailed: boolean;
  revision: number;
}) {
  const [editing, setEditing] = usePageState(
    "nameDraft",
    undefined,
    !blocks && !detail,
  );
  const [adding, setAdding] = useState(false);
  const targetKey = detail && candidateKey(detail.candidate.usage.tag);
  const draft =
    detail?.draft?.libraryUid === libraryUid &&
    detail.draft.target === targetKey
      ? detail.draft
      : undefined;
  const [pending, setPending] = useState<PendingRule>();
  function closeEditor() {
    if (detail) detail.setDraft();
    else setAdding(false);
  }
  function updated() {
    setEditing((current) => (current === editing ? undefined : current));
    closeEditor();
  }
  const rename = useTagChange(libraryUid, () => {
    updated();
    changed();
  });
  // 重读期间保留行和按下目标，但只接受在核实后完成的激活，不排队重放。
  function prepare(next: PendingRule) {
    if (ready && !busy) setPending(next);
  }
  function direct(kind: LocalMapping["action"]) {
    return rulePreference(libraryUid, kind, snapshot.cancellableBatchIds).skip;
  }
  // 宿主对照按分类和名称保存，确认时再核对正式项。离开或快照变化后不续写。
  const [checkingTarget, setCheckingTarget] = useState(false);
  const targetRead = useRef<AbortController>(null);
  const { report } = useFeedback();
  useLayoutEffect(
    () => () => {
      targetRead.current?.abort();
      targetRead.current = null;
    },
    [snapshot, ready, detail?.candidate],
  );
  const busy = saving || rename.busy || checkingTarget;
  async function confirm(rule: PendingRule, ids: number[]) {
    if (busy || targetRead.current || !ready || stale) return;
    if (detail) {
      const request = new AbortController();
      const tag = detail.candidate.usage.tag;
      targetRead.current = request;
      setCheckingTarget(true);
      try {
        const found = await exactTag(tag.namespace, tag.name);
        if (request.signal.aborted) return;
        if (found?.id !== tag.id || found.name !== tag.name) {
          report("目标标签已变化，请刷新后重新选择。");
          setPending(undefined);
          return;
        }
      } catch (error) {
        if (!request.signal.aborted) report(error);
        return;
      } finally {
        if (targetRead.current === request) targetRead.current = null;
        setCheckingTarget(false);
      }
    }
    await save(rule, ids, updated);
    setPending(undefined);
  }
  const checking = pending && !ready && !busy;
  const stale =
    pending &&
    !saving &&
    (pending.snapshot.revision !== snapshot.revision ||
      pending.snapshot.cancellableBatchIds.join() !==
        snapshot.cancellableBatchIds.join());
  return (
    <div className={detail || blocks ? "rule-view" : "name-table"}>
      {detail && rawIssue}
      {blocks ? (
        <BlockManagement
          {...blocks}
          revision={revision}
          rawIssue={rawIssue}
          rawFailed={rawFailed}
          raw={
            {
              rows: snapshot.rows,
              onFilterTag,
              busy,
              direct: direct("clear"),
              ready,
              clear: (terms) =>
                prepare({
                  changes: terms.map((term) => rule(term.rawTag, "clear")),
                  snapshot,
                }),
            } satisfies RawBlocks
          }
        />
      ) : detail ? (
        <CandidateNames
          {...detail}
          rows={ready ? snapshot.rows : undefined}
          addRaw={
            busy || !ready
              ? undefined
              : () =>
                  detail.setDraft({
                    libraryUid,
                    target: candidateKey(detail.candidate.usage.tag),
                    raw: "",
                  })
          }
        />
      ) : (
        <NameTable
          rows={snapshot.rows}
          direct={{ clear: direct("clear"), block: direct("block") }}
          blockedOnly={false}
          onFilterTag={onFilterTag}
          busy={busy}
          revision={snapshot.revision}
          editing={editing}
          setEditing={setEditing}
          change={(source, target) => {
            if (ready) void rename.change(source, target);
          }}
          map={(entry) => prepare({ changes: [entry], snapshot })}
          add={() => setAdding(true)}
          act={(terms, action) =>
            prepare({
              changes: terms.map((term) => rule(term.rawTag, action)),
              action:
                action === "clear" && terms[0].status !== "blocked"
                  ? "恢复默认"
                  : undefined,
              snapshot,
            })
          }
        />
      )}
      {/* 重读失败时草稿仍在主表，弹窗须让出重试入口。 */}
      {(detail ? ready && !!draft : adding) && (
        <MappingEditor
          draft={
            detail && draft
              ? {
                  raw: draft.raw,
                  change: (raw) => detail.setDraft({ ...draft, raw }),
                }
              : undefined
          }
          direct={!detail && direct("map")}
          target={detail?.candidate.usage.tag}
          existing={snapshot.rows}
          entry={
            detail
              ? {
                  rawTag: "",
                  action: "map",
                  namespace: detail.candidate.usage.tag.namespace,
                  name: detail.candidate.usage.tag.name,
                }
              : rule("", "clear")
          }
          close={closeEditor}
          busy={busy}
          save={(entry) => prepare({ changes: [entry], snapshot })}
        />
      )}
      {checking || stale ? (
        <Modal
          title={checking ? "正在核对原词规则" : "原词规则已变化"}
          className="tag-settings-dialog"
          onClose={() => setPending(undefined)}
        >
          <h2>{checking ? "正在核对原词规则" : "原词规则已变化"}</h2>
          <p>
            {checking
              ? "正在读取次级 Tag 表和未完成的批次。"
              : "次级 Tag 表或未完成的批次有变化，请核对后重新操作。"}
          </p>
          <div className="dialog-actions">
            <button autoFocus onClick={() => setPending(undefined)}>
              {checking ? "取消" : "返回核对"}
            </button>
          </div>
        </Modal>
      ) : (
        pending && (
          <RuleConfirm
            libraryUid={libraryUid}
            force={!!detail}
            changes={pending.changes}
            action={pending.action}
            cancellableBatchIds={pending.snapshot.cancellableBatchIds}
            busy={busy}
            onCancel={() => setPending(undefined)}
            onConfirm={(ids) => void confirm(pending, ids)}
          />
        )
      )}
      {rename.dialog}
    </div>
  );
}
