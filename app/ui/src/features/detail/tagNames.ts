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

const titleConnectors = new Set([
  "a",
  "an",
  "the",
  "and",
  "but",
  "or",
  "nor",
  "for",
  "so",
  "yet",
  "as",
  "at",
  "by",
  "in",
  "of",
  "on",
  "to",
  "up",
  "via",
  "from",
  "into",
  "with",
]);

// 仅用于标签显示。定位、编辑和提交始终使用原名。
export function displayTagName(namespace: string | null, name: string) {
  if (namespace !== "ip") return name;
  // 奇数位置是完整单词。保留分隔符、撇号、官方拼写和非英文词。
  const parts = name.split(/([\p{L}\p{N}\p{M}]+(?:['’][\p{L}\p{N}\p{M}]+)*)/u);
  for (let i = 1; i < parts.length; i += 2) {
    const word = parts[i];
    if (!/^[A-Za-z][a-z'’]*$/u.test(word)) continue;
    const internal = i > 1 && i < parts.length - 2;
    parts[i] =
      internal && titleConnectors.has(word.toLowerCase())
        ? word.toLowerCase()
        : word[0].toUpperCase() + word.slice(1);
  }
  return parts.join("");
}
