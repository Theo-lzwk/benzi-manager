import { useEffect, useId, useState, type KeyboardEvent } from "react";
import { Icon } from "../../components/Icon";
import { commands, type TagDto, type TagNamespace } from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { namespaces, tagNames } from "./tagNames";

export function TagEditor({
  disabled,
  add,
}: {
  disabled: boolean;
  add: (namespace: TagNamespace, name: string) => Promise<boolean>;
}) {
  const [namespace, setNamespace] = useState<TagNamespace>("personal");
  const [text, setText] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const [matches, setMatches] = useState<{ key: string; tags: TagDto[] }>();
  const listId = useId();
  const { report } = useFeedback();
  const prefix = text.trim();
  const key = namespace + ":" + prefix;
  const suggestions = open && matches?.key === key ? matches.tags : [];

  useEffect(() => {
    if (!prefix || !open || disabled) return;
    let current = true;
    const timer = setTimeout(() => {
      void commands.tagsList({ namespace, prefix, limit: 8 }).then(
        (tags) => {
          if (current) setMatches({ key, tags });
        },
        (error: unknown) => {
          if (current) report(error);
        },
      );
    }, 120);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [namespace, prefix, open, key, disabled, report]);

  function submit(name: string) {
    if (!name.trim() || disabled) return;
    setOpen(false);
    setActive(-1);
    void add(namespace, name.trim()).then((success) => {
      if (success) setText("");
    });
  }

  function keyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "Enter") {
      event.preventDefault();
      submit(suggestions[active]?.name ?? prefix);
    } else if (event.key === "Escape" && open && suggestions.length) {
      event.preventDefault();
      event.stopPropagation();
      setOpen(false);
    } else if (
      (event.key === "ArrowDown" || event.key === "ArrowUp") &&
      suggestions.length
    ) {
      event.preventDefault();
      setActive((index) =>
        event.key === "ArrowDown"
          ? Math.min(suggestions.length - 1, index + 1)
          : Math.max(0, index - 1),
      );
    }
  }

  return (
    <form
      className="tag-editor"
      onSubmit={(event) => {
        event.preventDefault();
        submit(prefix);
      }}
    >
      <select
        aria-label="标签命名空间"
        disabled={disabled}
        value={namespace}
        onChange={(event) => {
          setNamespace(event.target.value as TagNamespace);
          setActive(-1);
          setMatches(undefined);
        }}
      >
        {namespaces.map((name) => (
          <option key={name} value={name}>
            {tagNames[name]}
          </option>
        ))}
      </select>
      <div className="tag-input">
        <input
          role="combobox"
          aria-label="标签名称"
          aria-autocomplete="list"
          aria-expanded={suggestions.length > 0}
          aria-controls={suggestions.length ? listId : undefined}
          aria-activedescendant={
            suggestions[active] ? listId + "-" + active : undefined
          }
          placeholder="输入标签"
          value={text}
          readOnly={disabled}
          onFocus={() => setOpen(true)}
          onBlur={() => setOpen(false)}
          onChange={(event) => {
            setText(event.target.value);
            setActive(-1);
            setOpen(true);
          }}
          onKeyDown={keyDown}
        />
        {suggestions.length > 0 && (
          <ul
            id={listId}
            className="tag-suggestions"
            role="listbox"
            aria-label="标签建议"
          >
            {suggestions.map((tag, index) => (
              <li
                key={tag.id}
                role="option"
                id={listId + "-" + index}
                aria-selected={index === active}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => submit(tag.name)}
              >
                {tag.name}
                <span>{tag.workCount}</span>
              </li>
            ))}
          </ul>
        )}
      </div>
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
