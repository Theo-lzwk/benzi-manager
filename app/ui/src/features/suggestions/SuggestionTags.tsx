import { providerName } from "../tags/OnlineLookup";
import { TagChip } from "../../components/TagChip";
import type { SuggestionDto } from "../../ipc";
import { tagNames } from "../detail/tagNames";
import { highConfidence } from "./suggestionActions";

export function SuggestionTags({
  summary = false,
  items,
  busy,
  decide,
}: {
  summary?: boolean;
  items: SuggestionDto[];
  busy: boolean;
  decide: (id: number, accept: boolean) => void;
}) {
  return (
    <ul
      className="suggestion-tags"
      aria-label={summary ? "建议 Tag" : undefined}
    >
      {items.map(({ id, namespace, name, confidence, sourceProvider }) => (
        <TagChip
          key={id}
          variant="pending"
          summary={summary}
          name={name}
          label={
            tagNames[namespace] +
            "：" +
            name +
            (sourceProvider ? " · 来自 " + providerName(sourceProvider) : "")
          }
          lowConfidence={confidence < highConfidence}
          busy={busy}
          onDecide={(accept) => decide(id, accept)}
        />
      ))}
    </ul>
  );
}
