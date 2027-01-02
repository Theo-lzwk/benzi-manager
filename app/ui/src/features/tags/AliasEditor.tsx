import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { Modal, ConfirmDialog } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import {
  commands,
  type TagAliasDto,
  type TagDto,
  type TagNamespace,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import { displayTagName, normalizeTag, tagNames } from "../detail/tagNames";
import { ExistingTagPicker, tagCaption } from "./ExistingTagPicker";
import { NamespaceSelect } from "./NamespaceSelect";
import { useAliasActions } from "./useAliasActions";
import { useTagChange } from "./useTagChange";
import "./aliasEditor.css";

const modes = {
  existing: "已有标签",
  manual: "手动指定",
  ignore: "忽略此写法",
} as const;

type Draft = {
  mode: keyof typeof modes;
  pattern: string;
  selected?: TagDto;
  namespace: TagNamespace | null;
  name: string;
};

// 提示语仅重复展示输入，不截断实际选择、编辑或提交的名称。
function brief(text: string) {
  const chars = Array.from(text);
  return chars.length > 16
    ? chars.slice(0, 9).join("") + "…" + chars.slice(-5).join("")
    : text;
}

export function AliasEditor({
  original,
  target,
  close,
  changed,
  reload,
  revision,
}: {
  original?: TagAliasDto;
  target?: TagDto;
  close: () => void;
  changed: () => void;
  reload?: () => void;
  revision?: number;
}) {
  const [draft, setDraft] = useState<Draft>(() => ({
    // 旧规则没有目标 ID，保留原始分类和名称，不能猜选同名标签。
    mode: !original ? "existing" : original.namespace ? "manual" : "ignore",
    pattern: original?.pattern ?? "",
    name: original?.name ?? "",
    namespace: original?.namespace ?? null,
    selected: target,
  }));
  const [confirming, setConfirming] = useState(false);
  const [beforeCorrection, setBeforeCorrection] = useState<Draft>();
  const [lookup, setLookup] = useState<"source" | "target">();
  const [rename, setRename] = useState<TagDto>();
  const field = useRef<HTMLInputElement>(null);
  const returning = useRef(false);
  const id = useId();
  const { notify } = useFeedback();
  const {
    busy,
    writing,
    save,
    problem,
    clearProblem,
    cancel: cancelRead,
    status,
  } = useAliasActions(changed);
  const { mode, pattern, selected } = draft;
  const ignore = mode === "ignore";
  const destination = mode === "existing" ? selected : draft;
  const name = destination?.name ?? "";
  const namespace = destination?.namespace ?? null;
  const same =
    !ignore &&
    !!normalizeTag(pattern) &&
    normalizeTag(pattern) === normalizeTag(name);
  const title = original ? "修改模糊关键词" : "增加模糊关键词";
  function missingField() {
    if (!ignore && !namespace)
      return mode === "existing" ? "请先选择已有标签" : "请选择目标分类";
    if (!ignore && !normalizeTag(name)) return "请填写目标标签";
    if (!normalizeTag(pattern))
      return ignore ? "请填写要忽略的原写法" : "请填写模糊关键词";
    if (same) return "模糊关键词与标签名称相同，请换个写法。";
    return "";
  }
  const missing = missingField();
  const ready = !missing && !busy && !lookup && !rename;

  // 从改名返回会重挂弹窗，先为 showModal 指定焦点。嵌套查找关闭时则等其归还焦点。
  useLayoutEffect(() => {
    if (field.current && returning.current) field.current.autofocus = true;
  }, [rename]);

  useEffect(() => {
    if (
      !lookup &&
      !rename &&
      (draft.selected || original || returning.current)
    ) {
      returning.current = false;
      field.current?.focus();
    }
  }, [draft.selected, lookup, original, rename]);

  function update(patch: Partial<Draft>) {
    clearProblem();
    setDraft({ ...draft, ...patch });
  }

  function choose(tag: TagDto) {
    if (lookup === "source") {
      setBeforeCorrection(draft);
      // 只有用户明确选择了与原写法同名的正式标签，才把原目标作为待确认的新别名。
      const fromPattern = normalizeTag(tag.name) === normalizeTag(pattern);
      update({
        mode: "existing",
        selected: tag,
        pattern: fromPattern ? (same || ignore ? "" : name) : pattern,
      });
    } else {
      update({ selected: tag });
    }
    setLookup(undefined);
  }

  function cancel() {
    if (!cancelRead()) return;
    if (problem) reload?.();
    close();
  }

  function submit() {
    if (!ready) return;
    save(
      {
        id: original?.id ?? null,
        pattern,
        namespace: ignore ? null : namespace,
        name: ignore ? null : name,
      },
      mode === "existing" ? selected : undefined,
      original,
      () => {
        close();
        notify("已排队重新识别 Tag");
      },
    );
  }

  if (rename)
    return (
      <RenameFromAlias
        tag={rename}
        initial={
          !ignore && normalizeTag(pattern) === normalizeTag(rename.name)
            ? name
            : ""
        }
        close={() => {
          returning.current = true;
          setRename(undefined);
        }}
        done={() => {
          close();
          changed();
        }}
      />
    );

  return (
    <Modal
      title={title}
      onClose={cancel}
      className="tag-settings-dialog alias-editor"
    >
      <h3>{title}</h3>
      <div className="alias-choice" role="radiogroup" aria-label="处理方式">
        {(Object.keys(modes) as (keyof typeof modes)[]).map((key) => (
          <label key={key}>
            <input
              type="radio"
              name="alias-action"
              checked={mode === key}
              disabled={busy}
              onChange={() => update({ mode: key })}
            />
            {modes[key]}
          </label>
        ))}
      </div>
      {mode === "existing" &&
        (selected ? (
          <div
            className="alias-target"
            role="group"
            aria-label={tagCaption(selected)}
          >
            <Icon name="tag" />
            <strong title={selected.name}>
              {displayTagName(selected.namespace, selected.name)}
            </strong>
            <span>{tagNames[selected.namespace]}</span>
            <button
              type="button"
              disabled={busy}
              onClick={() => setLookup("target")}
            >
              更换
            </button>
          </div>
        ) : (
          <ExistingTagPicker revision={revision} onSelect={choose} />
        ))}
      {mode === "manual" && (
        <div className="alias-manual tag-settings-form">
          <NamespaceSelect
            label="目标分类"
            value={draft.namespace}
            empty="请选择分类"
            disabled={busy}
            onChange={(namespace) => update({ namespace })}
          />
          <label>
            目标标签
            <input
              disabled={busy}
              value={draft.name}
              placeholder="输入显示名称"
              onChange={({ currentTarget }) =>
                update({ name: currentTarget.value })
              }
            />
          </label>
        </div>
      )}
      <form
        className="tag-settings-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (target && ready) setConfirming(true);
          else submit();
        }}
      >
        <div className="alias-pattern">
          <label htmlFor={id}>
            {ignore ? "原写法" : "模糊关键词（原写法）"}
          </label>
          <input
            id={id}
            ref={field}
            title={pattern || undefined}
            required
            placeholder={ignore ? "要跳过的写法" : "输入另一个名字或缩写"}
            value={pattern}
            disabled={busy}
            aria-invalid={!!problem || same || undefined}
            aria-describedby={id + "-hint"}
            onChange={({ currentTarget }) =>
              update({ pattern: currentTarget.value })
            }
          />
          <button
            type="button"
            disabled={busy}
            onClick={() => setLookup("source")}
          >
            <Icon name="search" />
            找已有标签
          </button>
        </div>
        <div id={id + "-hint"} className="alias-hint">
          {status ? (
            <p role="status">{status}</p>
          ) : problem ? (
            <p role="alert" className="text-danger">
              {problem}
            </p>
          ) : (
            <p
              role="status"
              className={same ? "text-danger" : "tag-settings-hint"}
            >
              {missing ||
                (ignore
                  ? "本库识别到这个写法时跳过，不添加标签。"
                  : mode === "existing"
                    ? `搜索包含模糊关键词时，搜「${brief(pattern)}」也能找到「${brief(selected ? displayTagName(selected.namespace, name) : name)}」。`
                    : `「${brief(pattern)}」将对应到「${brief(name)} · ${namespace && tagNames[namespace]}」。`)}
            </p>
          )}
          {!ignore && <p>这条规则也会影响本库的标签建议和导入。</p>}
          {ignore && original?.namespace && (
            <p>保存后将替换该写法的原有对应。</p>
          )}
          {beforeCorrection && (
            <button
              type="button"
              disabled={busy}
              onClick={() => {
                update(beforeCorrection);
                setBeforeCorrection(undefined);
              }}
            >
              恢复原输入
            </button>
          )}
        </div>
        <div className="dialog-actions">
          <button type="button" disabled={writing} onClick={cancel}>
            取消
          </button>
          <button type="submit" className="primary" disabled={!ready}>
            {ignore ? "保存忽略规则" : "保存"}
          </button>
        </div>
      </form>
      {confirming && (
        <ConfirmDialog
          title="核对模糊关键词规则"
          action="确认保存"
          actionClass="primary"
          busy={busy}
          message={
            <>
              <p>
                「{pattern}」 →{" "}
                {ignore
                  ? "忽略此写法"
                  : (namespace && tagNames[namespace]) + " · " + name}
              </p>
              <p>此规则应用于本库后续标签识别。</p>
            </>
          }
          onCancel={() => setConfirming(false)}
          onConfirm={() => {
            setConfirming(false);
            submit();
          }}
        />
      )}
      {lookup && (
        <Modal
          title="查找已有标签"
          className="tag-settings-dialog alias-editor"
          onClose={() => setLookup(undefined)}
        >
          <h3>查找已有标签</h3>
          {lookup === "source" && (
            <p className="tag-settings-hint">
              {pattern.trim() && name.trim() && !ignore && !same
                ? `若「${brief(pattern)}」是正式名，选它后可以把「${brief(name)}」填作模糊关键词，或改为新的显示名。`
                : "选一个正式标签，给它增加模糊关键词或修改显示名。"}
            </p>
          )}
          <ExistingTagPicker
            revision={revision}
            initialQuery={lookup === "source" ? pattern : ""}
            onSelect={choose}
            actionLabel={lookup === "source" ? "给它增加模糊关键词" : undefined}
            renderExtra={
              lookup === "source"
                ? (tag) => (
                    <button
                      type="button"
                      aria-label={`改名 ${tagCaption(tag)}`}
                      onClick={() => {
                        setRename(tag);
                        setLookup(undefined);
                      }}
                    >
                      <Icon name="edit" />
                      改名
                    </button>
                  )
                : undefined
            }
          />
          <div className="dialog-actions">
            <button type="button" onClick={() => setLookup(undefined)}>
              取消
            </button>
          </div>
        </Modal>
      )}
    </Modal>
  );
}

function RenameFromAlias({
  tag,
  initial,
  close,
  done,
}: {
  tag: TagDto;
  initial: string;
  close: () => void;
  done: () => void;
}) {
  const [name, setName] = useState(initial);
  const status = useResource(commands.localImportStatus);
  const rename = useTagChange(status.value?.libraryUid, done, {
    alwaysConfirm: true,
  });
  const ready =
    !!status.value &&
    !rename.busy &&
    !!normalizeTag(name) &&
    name.trim() !== tag.name;
  return (
    <Modal
      title="修改标签名称"
      className="tag-settings-dialog alias-editor"
      onClose={() => {
        if (!rename.busy) close();
      }}
    >
      <h3>修改标签名称</h3>
      <strong>{tagCaption(tag)}</strong>
      <p className="tag-settings-hint">
        将修改本库的正式名称，保留旧名关联。此处不提交模糊关键词草稿。
      </p>
      <form
        className="tag-settings-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (ready)
            void rename.change(tag, { namespace: tag.namespace, name });
        }}
      >
        <label>
          新显示名
          <input
            autoFocus
            required
            value={name}
            disabled={rename.busy}
            onChange={(event) => setName(event.currentTarget.value)}
          />
        </label>
        {status.error && (
          <button type="button" onClick={status.reload}>
            重试读取资料库
          </button>
        )}
        <div className="dialog-actions">
          <button type="button" disabled={rename.busy} onClick={close}>
            取消
          </button>
          <button type="submit" className="primary" disabled={!ready}>
            查看改名影响
          </button>
        </div>
      </form>
      {rename.dialog}
    </Modal>
  );
}
