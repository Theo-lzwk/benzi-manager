import type { TagDto } from "../../ipc";
import { displayTagName, tagNames } from "../detail/tagNames";

export function TagWorkCount({
  tag,
  onFilterTag,
  count = tag?.workCount ?? 0,
  disabled,
}: {
  tag: TagDto | null;
  onFilterTag: (tag: TagDto) => void;
  count?: number;
  disabled?: boolean;
}) {
  if (!tag || count === 0) return <span className="muted">0 部</span>;
  return (
    <button
      type="button"
      className="library-link"
      title={`在资料库按「${tagNames[tag.namespace]} · ${displayTagName(tag.namespace, tag.name)}」筛选`}
      disabled={disabled}
      onClick={() => onFilterTag(tag)}
    >
      {count} 部
    </button>
  );
}
