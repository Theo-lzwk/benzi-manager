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

export function normalizeTag(name: string) {
  return name.normalize("NFKC").trim().toLowerCase();
}
