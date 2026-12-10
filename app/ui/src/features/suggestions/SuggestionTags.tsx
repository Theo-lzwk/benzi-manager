import type { SuggestionDto } from "../../ipc";
import { tagNames } from "../detail/tagNames";
import { highConfidence } from "./suggestionActions";

export function SuggestionTags({
  items,
  busy,
  decide,
}: {
  items: SuggestionDto[];
  busy: boolean;
  decide: (id: number, accept: boolean) => void;
}) {
  return (
    <ul className="suggestion-tags">
      {items.map(({ id, namespace, name, confidence }) => (
        <li
          key={id}
          className="tag automatic"
          data-low-confidence={confidence < highConfidence}
        >
          <span>
            {tagNames[namespace]}：{name}
          </span>
          <button
            type="button"
            aria-label={"接受建议 " + name}
            aria-keyshortcuts="Enter Delete"
            disabled={busy}
            onClick={() => decide(id, true)}
            onKeyDown={(event) => {
              if (event.key === "Enter" || event.key === "Delete") {
                event.preventDefault();
                if (!event.repeat) decide(id, event.key === "Enter");
              }
            }}
          >
            ✓
          </button>
          <button
            type="button"
            aria-label={"拒绝建议 " + name}
            disabled={busy}
            onClick={() => decide(id, false)}
          >
            ✕
          </button>
        </li>
      ))}
    </ul>
  );
}
