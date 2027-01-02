import type { TagNamespace } from "../../ipc";
import { namespaces, tagNames } from "../detail/tagNames";

export function NamespaceSelect({
  value,
  onChange,
  empty = "全部",
  label = "命名空间",
  disabled,
}: {
  value: TagNamespace | null;
  onChange: (value: TagNamespace | null) => void;
  empty?: string;
  label?: string;
  disabled?: boolean;
}) {
  return (
    <label>
      {label}
      <select
        value={value ?? ""}
        disabled={disabled}
        onChange={({ currentTarget }) =>
          onChange(
            namespaces.find((name) => name === currentTarget.value) ?? null,
          )
        }
      >
        <option value="">{empty}</option>
        {namespaces.map((name) => (
          <option key={name} value={name}>
            {tagNames[name]}
          </option>
        ))}
      </select>
    </label>
  );
}
