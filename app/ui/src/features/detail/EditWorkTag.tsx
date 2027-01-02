import { useState } from "react";
import { Modal } from "../../components/Feedback";
import { commands, type TagDto, type TagNamespace } from "../../ipc";
import { useResource } from "../../state/useResource";
import { useTagChange } from "../tags/useTagChange";
import { namespaces, tagNames } from "./tagNames";

export function EditWorkTag({
  tag,
  close,
  refresh,
}: {
  tag: TagDto;
  close: () => void;
  refresh: () => void;
}) {
  const status = useResource(commands.localImportStatus);
  const [name, setName] = useState(tag.name);
  const [namespace, setNamespace] = useState(tag.namespace);
  const { busy, change, dialog } = useTagChange(
    status.value?.libraryUid,
    () => {
      refresh();
      close();
    },
  );
  const disabled =
    busy ||
    !status.value ||
    !name.trim() ||
    (tag.name === name.trim() && namespace === tag.namespace);
  return (
    <>
      <Modal
        title="修改本库标签"
        className="tag-settings-dialog"
        closeOnBackdrop={false}
        onClose={() => {
          if (!busy) close();
        }}
      >
        <h2>修改本库标签</h2>
        <form
          className="tag-settings-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (!disabled) void change(tag, { name, namespace });
          }}
        >
          <label>
            分类
            <select
              className="tag-category"
              disabled={busy}
              value={namespace}
              onChange={(e) =>
                setNamespace(e.currentTarget.value as TagNamespace)
              }
            >
              {namespaces.map((k) => (
                <option key={k} value={k}>
                  {tagNames[k]}
                </option>
              ))}
            </select>
          </label>
          <label>
            名称
            <input
              autoFocus
              required
              value={name}
              disabled={busy}
              onChange={(e) => setName(e.currentTarget.value)}
            />
          </label>
          <p className="tag-settings-hint">
            将同步更新 {tag.workCount}{" "}
            部作品和关联的原名称，后续导入沿用新名称。
          </p>
          {status.error && (
            <button type="button" onClick={status.reload}>
              重试读取资料库
            </button>
          )}
          <div className="dialog-actions">
            <button type="button" disabled={busy} onClick={close}>
              取消
            </button>
            <button type="submit" className="primary" disabled={disabled}>
              保存
            </button>
          </div>
        </form>
        {dialog}
      </Modal>
    </>
  );
}
