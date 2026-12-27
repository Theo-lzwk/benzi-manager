import { useCallback, useId, useState } from "react";
import { Modal } from "../../components/Feedback";
import {
  commands,
  type LocalMapping,
  type LocalVocabulary,
  type TagNamespace,
  type TagDto,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import { normalizeTag } from "../detail/tagNames";
import { NameTable } from "./NameTable";
import { RuleConfirm } from "./RuleConfirm";
import { useTagChange } from "./useTagChange";
import { categories } from "./ImportRules";

export const ruleWarning = "只指定这个原词后续的对应，保留已有作品的 Tag。";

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
              {tag.workCount} 部
            </option>
          ))}
      </datalist>
    </label>
  );
}

// 对齐 local_metadata::mapping::key，只按第一个半角冒号分隔来源。
function termKey(raw: string) {
  const split = raw.indexOf(":");
  const source = split < 0 ? "" : raw.slice(0, split);
  return [normalizeTag(source), normalizeTag(raw.slice(split + 1))] as const;
}

export function MappingEditor({
  entry,
  close,
  save,
  busy,
  existing,
}: {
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
  const [raw, setRaw] = useState(entry.rawTag);
  const [source, word] = termKey(raw);
  const duplicate = existing?.find((row) => {
    const [prefix, name] = termKey(row.rawTag);
    return source === prefix && word === name;
  });
  return (
    <Modal
      title={entry.rawTag ? "编辑原词对照" : "新增对照"}
      className="tag-settings-dialog"
      onClose={() => {
        if (!busy) close();
      }}
    >
      <h2>{entry.rawTag ? "编辑原词对照" : "新增对照"}</h2>
      <div className="tag-settings-form">
        {entry.rawTag ? (
          <p>
            原词 · <strong>{raw}</strong>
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
        <label>
          归入分类
          <Category value={namespace} change={setNamespace} />
        </label>
        <TargetName namespace={namespace} name={name} change={setName} />
      </div>
      {duplicate && (
        <p role="alert">
          {duplicate.status === "blocked"
            ? "这个原名称已屏蔽，请先取消屏蔽。"
            : "已有这个原名称，请在对照表中编辑。"}
        </p>
      )}
      <p className="tag-settings-hint">{ruleWarning}</p>
      <div className="dialog-actions">
        <button disabled={busy} onClick={close}>
          取消
        </button>
        <button
          className="primary"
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
          记住对照
        </button>
      </div>
    </Modal>
  );
}

export function rule(rawTag: string, action: "block" | "clear"): LocalMapping {
  return { rawTag, action, name: null, namespace: null };
}

export function LocalMappings({
  revision,
  changed,
  blockedOnly,
  onFilterTag,
}: {
  onFilterTag: (tag: TagDto) => void;
  revision: number;
  changed: () => void;
  blockedOnly: boolean;
}) {
  const status = useResource(commands.localImportStatus);
  const uid = status.value?.libraryUid;
  return status.error ? (
    <button onClick={status.reload}>重试读取资料库</button>
  ) : uid ? (
    <Vocabulary
      key={uid}
      onFilterTag={onFilterTag}
      libraryUid={uid}
      revision={revision}
      changed={changed}
      blockedOnly={blockedOnly}
    />
  ) : (
    <p role="status">正在读取资料库…</p>
  );
}

function Vocabulary({
  libraryUid,
  revision,
  changed,
  blockedOnly,
  onFilterTag,
}: {
  onFilterTag: (tag: TagDto) => void;
  libraryUid: string;
  revision: number;
  changed: () => void;
  blockedOnly: boolean;
}) {
  const list = useResource(
    useCallback(() => commands.localVocabulary({ libraryUid }), [libraryUid]),
    revision,
  );
  const [editing, setEditing] = useState<string>();
  const [adding, setAdding] = useState(false);
  const [pending, setPending] = useState<{
    changes: LocalMapping[];
    action?: string;
    snapshot: LocalVocabulary;
  }>();
  const [saving, setSaving] = useState(false);
  const { report } = useFeedback();
  function updated() {
    setEditing(undefined);
    setAdding(false);
    changed();
  }
  const rename = useTagChange(libraryUid, updated);
  const busy = saving || rename.busy;
  const snapshot = list.value;
  async function save(cancelBatchIds: number[]) {
    if (!pending || busy) return;
    setSaving(true);
    try {
      await commands.localMappingSave({
        libraryUid,
        changes: pending.changes,
        revision: pending.snapshot.revision,
        cancelBatchIds,
      });
      updated();
    } catch (error) {
      report(error);
      list.reload();
    } finally {
      setPending(undefined);
      setSaving(false);
    }
  }
  if (list.error) return <button onClick={list.reload}>重试读取对照表</button>;
  if (!snapshot) return <p role="status">正在读取对照表…</p>;
  return (
    <section className="name-table">
      <NameTable
        rows={snapshot.rows}
        blockedOnly={blockedOnly}
        onFilterTag={onFilterTag}
        busy={busy}
        editing={editing}
        setEditing={setEditing}
        change={rename.change}
        map={(entry) => setPending({ changes: [entry], snapshot })}
        add={() => setAdding(true)}
        act={(terms, action) =>
          setPending({
            changes: terms.map((term) => rule(term.rawTag, action)),
            action:
              action === "clear" && terms[0].status !== "blocked"
                ? "恢复默认"
                : undefined,
            snapshot,
          })
        }
      />
      {adding && (
        <MappingEditor
          existing={snapshot.rows}
          entry={rule("", "clear")}
          close={() => setAdding(false)}
          busy={busy}
          save={(entry) => setPending({ changes: [entry], snapshot })}
        />
      )}
      {pending && (
        <RuleConfirm
          libraryUid={libraryUid}
          changes={pending.changes}
          action={pending.action}
          cancellableBatchIds={pending.snapshot.cancellableBatchIds}
          busy={busy}
          onCancel={() => setPending(undefined)}
          onConfirm={(ids) => void save(ids)}
        />
      )}
      {rename.dialog}
    </section>
  );
}
