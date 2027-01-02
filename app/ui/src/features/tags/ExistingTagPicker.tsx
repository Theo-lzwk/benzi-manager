import {
  useEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import type { TagDto, TagNamespace } from "../../ipc";
import { displayTagName, tagNames } from "../detail/tagNames";
import { NamespaceSelect } from "./NamespaceSelect";
import { TagPages } from "./TagResults";
import "./existingTagPicker.css";

export function tagCaption(tag: TagDto) {
  return `${displayTagName(tag.namespace, tag.name)} · ${tagNames[tag.namespace]}`;
}

// 只给出完整、显式选定的标签。查询也会命中别名组，不能从查询词推断正式名称。
export function ExistingTagPicker({
  initialQuery = "",
  revision = 0,
  onSelect,
  actionLabel,
  renderExtra,
}: {
  initialQuery?: string;
  revision?: number;
  onSelect: (tag: TagDto) => void;
  actionLabel?: string;
  renderExtra?: (tag: TagDto) => ReactNode;
}) {
  const [query, setQuery] = useState(initialQuery);
  const [namespace, setNamespace] = useState<TagNamespace | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const search = query.trim();

  useEffect(() => {
    // 选择器可能先于外层 Modal.showModal 挂载，也可能在已打开的窗口内切换。
    const input = field.current;
    if (input) {
      input.autofocus = true;
      input.focus();
    }
  }, []);

  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    if (
      event.nativeEvent.isComposing ||
      event.nativeEvent.keyCode === 229 ||
      event.shiftKey ||
      event.ctrlKey ||
      event.altKey ||
      event.metaKey
    )
      return;
    const target = event.target;
    if (target instanceof HTMLSelectElement) return;
    if (event.key === "Enter" && target === field.current) {
      event.preventDefault();
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const buttons = Array.from(
      event.currentTarget.querySelectorAll<HTMLButtonElement>(
        "button:not([disabled])",
      ),
    );
    const index = buttons.findIndex((button) => button === target);
    event.preventDefault();
    const next = index + (event.key === "ArrowDown" ? 1 : -1);
    if (next < 0) field.current?.focus();
    else buttons[next]?.focus();
  }

  return (
    <div className="existing-tag-picker" onKeyDown={navigate}>
      <div className="existing-tag-filters">
        <input
          ref={field}
          type="search"
          aria-label="搜索已有标签"
          placeholder="搜索名称或模糊关键词"
          value={query}
          onChange={(event) => setQuery(event.currentTarget.value)}
        />
        <NamespaceSelect
          label="分类"
          empty="全部"
          value={namespace}
          onChange={setNamespace}
        />
      </div>
      <div
        className="existing-tag-scroll"
        key={JSON.stringify([revision, namespace, search])}
      >
        <TagPages
          picker
          namespace={namespace}
          query={search || null}
          render={({ tag, works }) => (
            <>
              <button
                type="button"
                className="existing-tag-option"
                aria-label={`${actionLabel ?? "选择"} ${tagCaption(tag)}`}
                onClick={() => onSelect(tag)}
              >
                <span className="existing-tag-label">
                  <strong>{displayTagName(tag.namespace, tag.name)}</strong>
                  <span>{tagNames[tag.namespace]}</span>
                </span>
                {actionLabel ? (
                  <span>{actionLabel}</span>
                ) : (
                  <span className="muted">{works} 部</span>
                )}
              </button>
              {renderExtra?.(tag)}
            </>
          )}
        />
      </div>
    </div>
  );
}
