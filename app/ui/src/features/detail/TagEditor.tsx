import { useState, useEffect, useRef } from "react";
import { Icon } from "../../components/Icon";
import { commands, type TagNamespace } from "../../ipc";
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
  // 标签列表与编辑器同属一个详情区。仅悬停或键盘聚焦时读取名字，避免逐标签预取。
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => {
    const list = form.current?.parentElement?.querySelector(".detail-tags");
    if (!list) return;
    let current = true;
    async function describe(button: HTMLElement) {
      const id = Number(button.closest("li")?.id.slice("detail-tag-".length));
      const query = button.textContent;
      if (!query || !id) return;
      let cursor: number | null = null;
      do {
        const page = await commands.tagsUsage({
          namespace: null,
          query,
          cursor,
          limit: 200,
        });
        if (!current || button.textContent !== query) return;
        const item = page.items.find((row) => row.tag.id === id);
        if (item) {
          button.title = [item.tag.name, ...item.otherNames].join(" · ");
          return;
        }
        cursor = page.next;
      } while (cursor !== null);
    }
    function hover(event: Event) {
      const button = event.target;
      if (button instanceof HTMLElement && button.matches(".tag-filter-link")) {
        void describe(button).catch(() => {
          button.title = button.textContent ?? "";
        });
      }
    }
    list.addEventListener("mouseover", hover);
    list.addEventListener("focusin", hover);
    return () => {
      current = false;
      list.removeEventListener("mouseover", hover);
      list.removeEventListener("focusin", hover);
    };
  }, []);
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
      ref={form}
      className="tag-editor"
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
      <select
        aria-label="Tag 命名空间"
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
        label="Tag 名称"
        placeholder="输入 Tag"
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
        aria-label="添加 Tag"
        title="添加 Tag"
        disabled={disabled || !prefix}
      >
        <Icon name="plus" />
      </button>
    </form>
  );
}
