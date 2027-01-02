import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import {
  commands,
  type SearchAssist,
  type TagDto,
  type TagNamespace,
} from "../../ipc";
import { CountedOption, WorkCount } from "../../components/WorkCount";
import { useFeedback } from "../../state/feedback";
import { displayTagName, namespaces, tagNames } from "./tagNames";

type Lookup = { namespace: TagNamespace | null; prefix: string };

export function TagCombobox({
  label,
  placeholder,
  value,
  onChange,
  lookup,
  onPick,
  onEnter,
  onEmptyBackspace,
  onResetBackspace,
  disabled,
  countFor = (tag) => tag.workCount,
  hint,
  search,
  assist,
  searchActions,
}: {
  label: string;
  placeholder: string;
  value: string;
  onChange: (value: string) => void;
  lookup: Lookup | null;
  onPick: (tag: TagDto) => void;
  onEnter?: () => void;
  onEmptyBackspace?: () => void;
  onResetBackspace?: () => void;
  disabled?: boolean;
  countFor?: (tag: TagDto) => number | undefined;
  hint?: ReactNode;
  search?: boolean;
  assist?: SearchAssist;
  searchActions?: {
    choosing: boolean;
    composing: boolean;
    exact: (tag: TagDto, mode: "include" | "exclude") => void;
    dismiss: () => void;
    start: (text: string) => void;
    finish: (text: string) => void;
  };
}) {
  const [open, setOpen] = useState(false);
  const [activeIndex, setActive] = useState(-1);
  // 候选刷新后旧序号可能已指向另一个 Tag。键盘只接受本次主动选中的那一批。
  const [activeAssist, setActiveAssist] = useState<SearchAssist>();
  const active =
    !search || (assist && assist === activeAssist) ? activeIndex : -1;
  const [matches, setMatches] = useState<{ key: string; tags: TagDto[] }>();
  const { report } = useFeedback();
  const listId = useId();
  const searchInput = useRef<HTMLInputElement>(null);
  const focusedOption = useRef<HTMLButtonElement | null>(null);
  useLayoutEffect(() => {
    // 浏览器卸载获焦的候选时可能不发 blur。只接回落在 body 的焦点。
    const button = focusedOption.current;
    if (!button || button.isConnected) return;
    focusedOption.current = null;
    if (open && document.activeElement === document.body)
      searchInput.current?.focus({ preventScroll: true });
  }, [assist, open]);
  const prefix = lookup?.prefix;
  const namespace = lookup?.namespace ?? null;
  const key = JSON.stringify([namespace, prefix, value]);
  const suggestions =
    search && open && !disabled
      ? (assist?.suggestions.map((s) => s.tag) ?? [])
      : open && !disabled && prefix !== undefined && matches?.key === key
        ? matches.tags
        : [];
  const showHint =
    open && (!!value.trim() || !!searchActions?.choosing) && !!hint;

  useEffect(() => {
    if (search || prefix === undefined || !open || disabled) return;
    let current = true;
    const timer = setTimeout(() => {
      void commands
        .tagsList({ namespace, prefix: prefix || null, limit: 8 })
        .then(
          (tags) => {
            if (current) {
              setActive(-1);
              setMatches({
                key,
                tags: namespaces.flatMap((name) =>
                  tags.filter((tag) => tag.namespace === name),
                ),
              });
            }
          },
          (error: unknown) => {
            if (current) report(error);
          },
        );
    }, 200);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [search, namespace, prefix, open, disabled, key, report]);

  function dismiss() {
    searchActions?.dismiss();
    setOpen(false);
    setActive(-1);
    setMatches(undefined);
  }

  function pick(tag: TagDto) {
    dismiss();
    onPick(tag);
  }

  function keyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (
      event.nativeEvent.isComposing ||
      disabled ||
      (search && event.nativeEvent.keyCode === 229)
    )
      return;
    if (event.key === "Backspace" && value === "" && onEmptyBackspace) {
      event.preventDefault();
      if (!event.repeat) onEmptyBackspace();
      return;
    }
    onResetBackspace?.();
    if (event.key === "Enter") {
      event.preventDefault();
      const selected = suggestions[active];
      if (selected) pick(selected);
      else {
        dismiss();
        onEnter?.();
      }
    } else if (event.key === "Escape" && (showHint || suggestions.length)) {
      event.preventDefault();
      event.stopPropagation();
      dismiss();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (!suggestions.length) {
        if (lookup || value.trim()) setOpen(true);
        return;
      }
      event.preventDefault();
      const next =
        active < 0
          ? event.key === "ArrowDown"
            ? 0
            : suggestions.length - 1
          : active + (event.key === "ArrowDown" ? 1 : -1);
      const index = (next + suggestions.length) % suggestions.length;
      if (search) setActiveAssist(assist);
      setActive(index);
      document
        .getElementById(listId + "-" + index)
        ?.scrollIntoView?.({ block: "nearest" });
    }
  }

  return (
    <div
      className="tag-input"
      onFocusCapture={
        searchActions &&
        ((event) => {
          const target = event.target;
          focusedOption.current =
            target instanceof HTMLButtonElement &&
            target.closest(".search-suggestion")
              ? target
              : null;
        })
      }
      onBlur={(event) => {
        if (event.currentTarget.contains(event.relatedTarget)) return;
        if (searchActions) focusedOption.current = null;
        dismiss();
        onResetBackspace?.();
      }}
      onKeyDown={(event) => {
        if (
          event.key === "Escape" &&
          !event.nativeEvent.isComposing &&
          event.target instanceof HTMLButtonElement
        ) {
          event.stopPropagation();
          event.currentTarget.querySelector("input")?.focus();
          dismiss();
        }
      }}
    >
      <input
        ref={searchActions ? searchInput : undefined}
        type={search ? "search" : "text"}
        role="combobox"
        data-popover-focus
        aria-label={label}
        aria-autocomplete="list"
        aria-expanded={showHint || suggestions.length > 0}
        aria-controls={suggestions.length ? listId : undefined}
        aria-activedescendant={
          suggestions[active] ? listId + "-" + active : undefined
        }
        aria-describedby={showHint ? listId + "-hint" : undefined}
        placeholder={placeholder}
        value={value}
        readOnly={disabled}
        onFocus={() => setOpen(true)}
        onClick={() => setOpen(true)}
        onChange={(event) => {
          // 已取消的组合可能再投递一次组字，普通 insertText 仍按新输入处理。
          const native = event.nativeEvent;
          if (
            searchActions &&
            !searchActions.composing &&
            native instanceof InputEvent &&
            (native.isComposing || native.inputType === "insertCompositionText")
          )
            return;
          onChange(event.target.value);
          onResetBackspace?.();
          setMatches(undefined);
          setActive(-1);
          setOpen(true);
        }}
        onKeyDown={keyDown}
        onCompositionStart={
          searchActions &&
          ((event) => {
            setActive(-1);
            searchActions.start(event.currentTarget.value);
          })
        }
        onCompositionEnd={
          searchActions &&
          ((event) => {
            if (!searchActions.composing) {
              event.currentTarget.value = value;
              return;
            }
            searchActions.finish(event.currentTarget.value);
            setOpen(true);
          })
        }
      />
      {(showHint || suggestions.length > 0) && (
        <div className="tag-suggestions">
          {showHint && (
            <div id={listId + "-hint"} className="search-hint">
              {hint}
            </div>
          )}
          {suggestions.length > 0 && (
            <div id={listId} role="listbox" aria-label={label + "建议"}>
              {search
                ? assist?.suggestions.map(
                    ({ tag, matchedAlias, workCount }, index) => (
                      <div
                        className="search-suggestion"
                        key={tag.id + ":" + value}
                      >
                        <div
                          title={
                            searchActions?.choosing
                              ? "包含此 Tag"
                              : "补全搜索词"
                          }
                          role="option"
                          id={listId + "-" + index}
                          aria-selected={index === active}
                          onMouseDown={(event) => event.preventDefault()}
                          onClick={() => pick(tag)}
                        >
                          <span className="counted-option">
                            <span className="counted-option-label">
                              <small className="muted" aria-hidden="true">
                                {tagNames[tag.namespace]}{" "}
                              </small>
                              {displayTagName(tag.namespace, tag.name)}
                              {matchedAlias && (
                                <span className="muted"> · {matchedAlias}</span>
                              )}
                            </span>
                            <WorkCount count={workCount} />
                          </span>
                        </div>
                        {searchActions &&
                          (["include", "exclude"] as const).map((mode) => {
                            const action = mode === "include" ? "包含" : "排除";
                            return (
                              <button
                                type="button"
                                key={mode}
                                aria-label={
                                  action +
                                  " " +
                                  tagNames[tag.namespace] +
                                  "：" +
                                  displayTagName(tag.namespace, tag.name)
                                }
                                title={action + "此 Tag 的精确匹配"}
                                onMouseDown={(event) => event.preventDefault()}
                                onClick={(event) => {
                                  event.currentTarget
                                    .closest(".tag-input")
                                    ?.querySelector("input")
                                    ?.focus();
                                  dismiss();
                                  searchActions.exact(tag, mode);
                                }}
                              >
                                {action}
                              </button>
                            );
                          })}
                      </div>
                    ),
                  )
                : namespaces.map((name) => {
                    const options = suggestions
                      .map((tag, index) => ({ tag, index }))
                      .filter(({ tag }) => tag.namespace === name);
                    if (!options.length) return null;
                    return (
                      <div key={name} role="group" aria-label={tagNames[name]}>
                        <div className="suggestion-group" aria-hidden="true">
                          {tagNames[name]}
                        </div>
                        {options.map(({ tag, index }) => (
                          <div
                            key={tag.id}
                            role="option"
                            id={listId + "-" + index}
                            aria-selected={index === active}
                            onMouseDown={(event) => event.preventDefault()}
                            onClick={() => pick(tag)}
                          >
                            <CountedOption
                              label={displayTagName(tag.namespace, tag.name)}
                              count={countFor(tag)}
                              selected={index === active}
                            />
                          </div>
                        ))}
                      </div>
                    );
                  })}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
