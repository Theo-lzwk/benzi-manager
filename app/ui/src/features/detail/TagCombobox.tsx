import {
  useEffect,
  useId,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { commands, type TagDto, type TagNamespace } from "../../ipc";
import { CountedOption } from "../../components/WorkCount";
import { useFeedback } from "../../state/feedback";
import { namespaces, tagNames } from "./tagNames";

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
  countTotal,
  hint,
  search,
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
  countTotal?: number;
  hint?: ReactNode;
  search?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const [matches, setMatches] = useState<{ key: string; tags: TagDto[] }>();
  const { report } = useFeedback();
  const listId = useId();
  const prefix = lookup?.prefix;
  const namespace = lookup?.namespace ?? null;
  const key = JSON.stringify([namespace, prefix, value]);
  const suggestions =
    open && !disabled && prefix !== undefined && matches?.key === key
      ? matches.tags
      : [];
  const showHint = open && !!value.trim() && !!hint;

  useEffect(() => {
    if (prefix === undefined || !open || disabled) return;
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
  }, [namespace, prefix, open, disabled, key, report]);

  function dismiss() {
    setOpen(false);
    setActive(-1);
    setMatches(undefined);
  }

  function pick(tag: TagDto) {
    dismiss();
    onPick(tag);
  }

  function keyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.nativeEvent.isComposing || disabled) return;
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
      setActive(index);
      document
        .getElementById(listId + "-" + index)
        ?.scrollIntoView?.({ block: "nearest" });
    }
  }

  return (
    <div className="tag-input">
      <input
        type={search ? "search" : "text"}
        role="combobox"
        data-popover-focus
        aria-label={label}
        aria-autocomplete="list"
        aria-expanded={suggestions.length > 0}
        aria-controls={suggestions.length ? listId : undefined}
        aria-activedescendant={
          suggestions[active] ? listId + "-" + active : undefined
        }
        aria-describedby={showHint ? listId + "-hint" : undefined}
        placeholder={placeholder}
        value={value}
        readOnly={disabled}
        onFocus={() => setOpen(true)}
        onBlur={() => {
          dismiss();
          onResetBackspace?.();
        }}
        onChange={(event) => {
          onChange(event.target.value);
          onResetBackspace?.();
          setMatches(undefined);
          setActive(-1);
          setOpen(true);
        }}
        onKeyDown={keyDown}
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
              {namespaces.map((name) => {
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
                          label={tag.name}
                          count={countFor(tag)}
                          total={countTotal}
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
