function clean(title: string) {
  return title
    .normalize("NFKC")
    .replace(
      /\s*(?:\[(?:中国翻訳|DL版)\]|【(?:中国翻訳|DL版)】|\((?:中国翻訳|DL版)\))/giu,
      "",
    )
    .replace(/^(?:\s*(?:\[[^\]]*\]|\([^)]*\)|【[^】]*】))+/u, "")
    .replace(
      /(?:\s*(?:\[[^\]]*\]|【[^】]*】|\((?:中国翻訳|DL版)\)))+\s*$/iu,
      "",
    )
    .trim();
}
function stripVolume(title: string) {
  return title
    .replace(
      /[\s·._-]*(?:(?:第\s*|vol\.?\s*)?\d+(?:\s*[巻卷話话章集])?|[上下中](?:巻|卷)?)$/iu,
      "",
    )
    .trim();
}
export function suggestSeries(titles: string[]) {
  const names = titles.map(clean);
  if (!names.length) return [];
  let prefix = Array.from(names[0]);
  for (const name of names.slice(1)) {
    const characters = Array.from(name);
    let i = 0;
    while (i < prefix.length && prefix[i] === characters[i]) i++;
    prefix = prefix.slice(0, i);
  }
  const base = stripVolume(names[0]);
  const common = prefix
    .join("")
    .replace(/(?:第|vol\.?)?\s*$/iu, "")
    .replace(/[\s·._-]+$/u, "");
  return [
    ...new Set([
      names.every((n) => stripVolume(n) === base) ? base : "",
      names.length > 1 ? stripVolume(common) : "",
    ]),
  ].filter(Boolean);
}
