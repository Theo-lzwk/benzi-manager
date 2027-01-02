import { tagNames } from "../features/detail/tagNames";
const labels: Record<string, string> = {
  ...tagNames,
  artist: "作者",
  parody: "原作",
  female: "女性",
  male: "男性",
  mixed: "混合",
  other: "其他",
  misc: "杂项",
  reclass: "分类",
  cosplayer: "角色扮演者",
  ip: "原作",
  personal: "个人 Tag",
};
export function tagGroup(namespace: string | null) {
  return !namespace
    ? "待分类"
    : Object.hasOwn(labels, namespace)
      ? labels[namespace]
      : "其他 Tag";
}
export const kinds = {
  "": "全部类型",
  comic: "漫画",
  audio: "音声",
  novel: "小说",
  video: "视频",
  game: "游戏",
};
export function mediaName(kind: string) {
  return Object.hasOwn(kinds, kind) ? kinds[kind as keyof typeof kinds] : kind;
}

const translations = new Map(
  Object.entries({
    "language:chinese": "中文",
    "language:japanese": "日语",
    "language:english": "英语",
    "language:korean": "韩语",
    "language:translated": "已翻译",
    "language:original": "原文",
    "type:doujinshi": "同人志",
    "type:manga": "漫画",
    "type:artist cg": "画师图集",
    "type:game cg": "游戏图集",
    "type:novel": "小说",
    "attribute:full color": "全彩",
    "attribute:uncensored": "无修正",
    "attribute:translated": "已翻译",
  }),
);

export function tagLabel(tag: {
  namespace: string;
  name: string;
  nameZh?: string | null;
}) {
  if (["author", "artist", "circle", "group"].includes(tag.namespace))
    return tag.name;
  return (
    tag.nameZh?.trim() ||
    translations.get(tag.namespace + ":" + tag.name.trim().toLowerCase()) ||
    tag.name
  );
}
export function groupTags<T extends { namespace: string; name: string }>(
  tags: T[],
  query = "",
) {
  const groups = new Map<string, T[]>();
  for (const tag of tags) {
    const label = tagGroup(tag.namespace);
    if (
      !tag.name?.trim() ||
      !(label + tag.name + tagLabel(tag))
        .toLowerCase()
        .includes(query.toLowerCase())
    )
      continue;
    const list = groups.get(label) ?? [];
    list.push(tag);
    groups.set(label, list);
  }
  return [...groups];
}
