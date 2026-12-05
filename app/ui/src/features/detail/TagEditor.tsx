import { useState } from "react";
import { Icon } from "../../components/Icon";
import type { TagNamespace } from "../../ipc";
import { TagCombobox } from "./TagCombobox";
import { namespaces, splitTagInput, tagNames } from "./tagNames";

export function TagEditor({
  disabled,
  add,
  onEmptyBackspace,
  onResetBackspace,
}: {
  disabled: boolean;
  add: (namespace: TagNamespace, name: string) => Promise<boolean>;
  onEmptyBackspace?: () => void;
  onResetBackspace?: () => void;
}) {
  const [namespace, setNamespace] = useState<TagNamespace | null>(null);
  const [text, setText] = useState("");
  const { namespace: prefixNamespace, prefix } = splitTagInput(text);
  const scope = prefixNamespace ?? namespace;
  const lookup =
    prefix || prefixNamespace ? { namespace: scope, prefix } : null;

  function submit(name = prefix, selected = scope ?? "personal") {
    if (!name || disabled) return;
    void add(selected, name).then((success) => {
      if (success) setText("");
    });
  }

  return (
    <form
      className="tag-editor"
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
      <select
        aria-label="标签命名空间"
        disabled={disabled}
        value={namespace ?? ""}
        onChange={(event) => {
          setNamespace(
            namespaces.find((name) => name === event.target.value) ?? null,
          );
        }}
      >
        <option value="">自动（默认个人）</option>
        {namespaces.map((name) => (
          <option key={name} value={name}>
            {tagNames[name]}
          </option>
        ))}
      </select>
      <TagCombobox
        label="标签名称"
        placeholder="输入标签"
        value={text}
        onChange={setText}
        lookup={lookup}
        onPick={(tag) => submit(tag.name, tag.namespace)}
        onEnter={() => submit()}
        onEmptyBackspace={onEmptyBackspace}
        onResetBackspace={onResetBackspace}
        disabled={disabled}
      />
      <button
        type="submit"
        aria-label="添加标签"
        title="添加标签"
        disabled={disabled || !prefix}
      >
        <Icon name="plus" />
      </button>
    </form>
  );
}
