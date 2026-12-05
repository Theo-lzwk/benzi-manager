import type { TagNamespace } from "../../ipc";

export const tagNames: Record<TagNamespace, string> = {
  author: "作者",
  circle: "社团",
  ip: "IP",
  character: "角色",
  content: "内容",
  language: "语言",
  group: "汉化组",
  attribute: "属性",
  source: "来源",
  type: "类型",
  personal: "个人",
};
export const namespaces = Object.keys(tagNames) as TagNamespace[];

export function splitTagInput(text: string) {
  const separator = text.search(/[:：]/u);
  if (separator < 0) return { namespace: null, prefix: text.trim() };
  const head = normalizeTag(text.slice(0, separator));
  const namespace = namespaces.find(
    (name) => name === head || normalizeTag(tagNames[name]) === head,
  );
  return namespace
    ? { namespace, prefix: text.slice(separator + 1).trim() }
    : { namespace: null, prefix: text.trim() };
}

export function normalizeTag(name: string) {
  return name.normalize("NFKC").trim().toLowerCase();
}
