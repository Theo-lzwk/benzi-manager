import { boundLibrary } from "../ipc/desktop";

export const uiPrefix = "benzi.ui.";

// 旧版主题和阅读偏好属于原库。新版共享默认值使用独立键，不从旧键回退。
export const inheritedNames = [
  "theme",
  "accent",
  "reader.direction",
  "reader.fit",
  "reader.spread",
  "reader.coverAlone",
  "reader.animation",
  "reader.sideButtons",
  "reader.showAds",
  "reader.pinned",
] as const;

export type InheritedName = (typeof inheritedNames)[number];

// 与宿主 backup::scoped_preferences 保持一致。设备路径和联网开关不入包。
export const backedUpNames = [
  ...inheritedNames,
  "coverFit",
  "duplicates.size",
  "display.titleOnly",
  "display.fullTitles",
  "search.expandIp",
  "gridDensity",
  "hideMissing",
  "filterBarOpen",
  "listColumns",
  "libraryView",
  "libraryQuery",
  "libraryTagLabels",
] as const;

export const libraryNames = [
  ...backedUpNames,
  // 免确认仅属于该设备上的这一个库，不随备份迁移。
  "edition.confirmDelete",
  "ads.confirmDelete",
  "duplicates.confirmDelete",
  "reader.copyDir",
  "display.katakanaGloss",
] as const;

export function hasDefault(name: string): name is InheritedName {
  return (inheritedNames as readonly string[]).includes(name);
}

export function isLibraryName(name: string) {
  return (libraryNames as readonly string[]).includes(name);
}

export function libraryPrefix() {
  return uiPrefix + "library." + boundLibrary().libraryUid + ".";
}

export function prefKey(name: string) {
  return (isLibraryName(name) ? libraryPrefix() : uiPrefix) + name;
}

export function ruleKeys() {
  const prefix = uiPrefix + "ruleConfirm." + boundLibrary().libraryUid + ".";
  return ["block.屏蔽", "clear.取消屏蔽", "map.记住对照", "map.修改分类"].map(
    (action) => prefix + action,
  );
}
