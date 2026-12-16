import { URL as FileURL } from "node:url";
import { readFileSync } from "node:fs";

// 只跳过当前导入链上的环，重复导入仍按原位置展开。
export function loadCss(url, parents = []) {
  if (parents.includes(url.href)) return "";
  return readFileSync(url, "utf8").replace(
    /\/\*[\s\S]*?\*\/|@import\s+["'](\.\.?\/[^"']+)["']\s*;/gu,
    (rule, path) =>
      path ? loadCss(new FileURL(path, url), [...parents, url.href]) : rule,
  );
}

// Vitest 默认移除 CSS 导入，按应用入口顺序加载实际样式。
export const styles =
  loadCss(new FileURL("../theme/tokens.css", import.meta.url)) +
  loadCss(new FileURL("../App.css", import.meta.url));
