import { useId, useState } from "react";
import { ConfirmDialog, Modal } from "../../components/Feedback";
import {
  commands,
  toIpcError,
  type TagAliasDto,
  type TagAliasUpsertArgs,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { tagNames } from "../detail/tagNames";
import { NamespaceSelect } from "./NamespaceSelect";

type AliasEditor = TagAliasDto | "new";

function AliasForm({
  alias,
  close,
  saved,
}: {
  alias: AliasEditor;
  close: () => void;
  saved: () => void;
}) {
  const [draft, setDraft] = useState<TagAliasUpsertArgs>(() =>
    alias === "new"
      ? { id: null, pattern: "", namespace: null, name: null }
      : alias,
  );
  const [conflict, setConflict] = useState(false);
  const [saving, setSaving] = useState(false);
  const { report } = useFeedback();
  const conflictId = useId();
  const title = alias === "new" ? "新增别名" : "编辑别名";

  async function save() {
    setSaving(true);
    setConflict(false);
    try {
      await commands.tagAliasesUpsert(draft);
      saved();
    } catch (error) {
      if (toIpcError(error).code === "conflict") setConflict(true);
      else report(error);
    } finally {
      setSaving(false);
    }
  }

  return (
    <Modal
      title={title}
      onClose={() => {
        if (!saving) close();
      }}
      className="tag-settings-dialog"
    >
      <h3>{title}</h3>
      <form
        className="tag-settings-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (
            !saving &&
            draft.pattern.trim() &&
            (draft.namespace === null || draft.name?.trim())
          )
            void save();
        }}
      >
        <label>
          原写法
          <input
            autoFocus
            required
            value={draft.pattern}
            disabled={saving}
            aria-invalid={conflict || undefined}
            aria-describedby={conflict ? conflictId : undefined}
            onChange={({ currentTarget }) => {
              setDraft({ ...draft, pattern: currentTarget.value });
              setConflict(false);
            }}
          />
        </label>
        {conflict && (
          <p role="alert" className="text-danger" id={conflictId}>
            这个写法已经有别名了
          </p>
        )}
        <NamespaceSelect
          value={draft.namespace}
          empty="忽略"
          disabled={saving}
          onChange={(namespace) =>
            setDraft({
              ...draft,
              namespace,
              name: namespace ? (draft.name ?? "") : null,
            })
          }
        />
        {draft.namespace !== null && (
          <label>
            目标 Tag 名
            <input
              required
              disabled={saving}
              value={draft.name ?? ""}
              onChange={({ currentTarget }) =>
                setDraft({ ...draft, name: currentTarget.value })
              }
            />
          </label>
        )}
        <div className="dialog-actions">
          <button type="button" disabled={saving} onClick={close}>
            取消
          </button>
          <button type="submit" className="primary" disabled={saving}>
            保存
          </button>
        </div>
      </form>
    </Modal>
  );
}

export function TagAliases({
  aliases,
  failed,
  reload,
  changed,
}: {
  aliases?: TagAliasDto[];
  failed: boolean;
  reload: () => void;
  changed: () => void;
}) {
  const [editor, setEditor] = useState<AliasEditor>();
  const [removing, setRemoving] = useState<TagAliasDto>();
  const [busy, setBusy] = useState(false);
  const { notify, report } = useFeedback();

  function updated() {
    changed();
    notify("已排队重新识别 Tag");
  }

  async function remove(alias: TagAliasDto) {
    setRemoving(undefined);
    setBusy(true);
    try {
      await commands.tagAliasesDelete({ id: alias.id });
      updated();
    } catch (error) {
      report(error);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="tag-settings-panel">
      <div className="tag-settings-heading">
        <h3>别名</h3>
        <button type="button" disabled={busy} onClick={() => setEditor("new")}>
          新增别名
        </button>
      </div>
      {failed && (
        <button type="button" onClick={reload}>
          重试读取别名
        </button>
      )}
      {!failed && aliases === undefined && <p role="status">正在读取别名…</p>}
      {aliases?.length === 0 && <p className="tag-settings-hint">还没有别名</p>}
      {!!aliases?.length && (
        <ul className="tag-settings-list">
          {aliases.map((alias) => (
            <li key={alias.id}>
              <div className="tag-settings-item">
                <strong>{alias.pattern}</strong>
                <span>
                  {" "}
                  →{" "}
                  {alias.namespace === null
                    ? "忽略"
                    : `${tagNames[alias.namespace]}：${alias.name}`}
                </span>
              </div>
              <div className="tag-settings-buttons">
                <button
                  type="button"
                  disabled={busy}
                  aria-label={`编辑别名 ${alias.pattern}`}
                  onClick={() => setEditor(alias)}
                >
                  编辑
                </button>
                <button
                  type="button"
                  disabled={busy}
                  aria-label={`删除别名 ${alias.pattern}`}
                  onClick={() => setRemoving(alias)}
                >
                  删除
                </button>
              </div>
            </li>
          ))}
        </ul>
      )}
      {editor && (
        <AliasForm
          alias={editor}
          close={() => setEditor(undefined)}
          saved={() => {
            setEditor(undefined);
            updated();
          }}
        />
      )}
      {removing && (
        <ConfirmDialog
          title="删除别名"
          message={`删除「${removing.pattern}」的别名？`}
          action="删除"
          onCancel={() => setRemoving(undefined)}
          onConfirm={() => void remove(removing)}
        />
      )}
    </section>
  );
}
