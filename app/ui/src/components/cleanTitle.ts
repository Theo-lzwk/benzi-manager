/**
 * 净化作品标题：移除方括号、圆括号、黑方头括号等外围元信息（作者、社团、汉化组、版本标识等），
 * 仅保留纯净核心标题；若移除后为空则安全回退原标题。
 * 桌面端与移动端共用本模块。
 */
const bracketPairs: readonly [string, string][] = [
  ["[", "]"],
  ["(", ")"],
  ["【", "】"],
  ["（", "）"],
  ["{", "}"],
  ["〈", "〉"],
  ["《", "》"],
  ["［", "］"],
];

function stripOuterBrackets(input: string): string {
  const openers = new Map(bracketPairs);
  const stack: string[] = [];
  let out = "";
  for (const ch of input) {
    if (stack.length > 0 && ch === stack[stack.length - 1]) {
      stack.pop();
      if (stack.length === 0) out += " ";
      continue;
    }
    const closer = openers.get(ch);
    if (closer) {
      stack.push(closer);
      continue;
    }
    if (stack.length === 0) out += ch;
  }
  return out;
}

export function cleanWorkTitle(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return raw;
  const cleaned = stripOuterBrackets(trimmed)
    .replace(/\s+/g, " ")
    .replace(/^[\s\-–—·•|:/\\]+|[\s\-–—·•|:/\\]+$/g, "")
    .trim();
  return cleaned || trimmed;
}
