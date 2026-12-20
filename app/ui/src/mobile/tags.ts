import { tagNames } from "../features/detail/tagNames";
const labels: Record<string, string> = {
  ...tagNames,
  ip: "原作",
  personal: "个人标签",
};
export function groupTags<T extends { namespace: string; name: string }>(
  tags: T[],
  query = "",
) {
  const groups = new Map<string, T[]>();
  for (const tag of tags) {
    const label = Object.hasOwn(labels, tag.namespace)
      ? labels[tag.namespace]
      : "其他标签";
    if (
      !tag.name?.trim() ||
      !(label + tag.name).toLowerCase().includes(query.toLowerCase())
    )
      continue;
    const list = groups.get(label) ?? [];
    list.push(tag);
    groups.set(label, list);
  }
  return [...groups];
}
