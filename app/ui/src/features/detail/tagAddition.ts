import {
  commands,
  toIpcError,
  type TagSelection,
  type WorkId,
  type TagNamespace,
  type TagCandidate,
  type TagCandidatePage,
  type TagDto,
} from "../../ipc";
import { tagRuleError } from "../tags/tagRuleErrors";
import { boundLibrary } from "../../ipc/desktop";
import { splitTagInput, tagNames } from "./tagNames";

export type Addition =
  | { kind: "existing"; tag: TagSelection }
  | { kind: "create"; tag: { namespace: TagNamespace; name: string } };

// 旧写入只在单独的分类核对后开放。凭据是否有效由宿主判定，不能按名称兜底。
function explain(error: unknown): never {
  const failure = toIpcError(tagRuleError(error));
  if (failure.code === "conflict" && failure.detail)
    throw { ...failure, message: failure.detail };
  throw failure;
}
export function addOne(workId: WorkId, choice: Addition) {
  return (
    choice.kind === "existing"
      ? commands.workAddExistingTag({ workId, selection: choice.tag })
      : commands.workAddTag({ workId, ...choice.tag })
  ).catch(explain);
}
export function addMany(workIds: WorkId[], choice: Addition) {
  return (
    choice.kind === "existing"
      ? commands.worksAddExistingTag({ workIds, selection: choice.tag })
      : commands.worksAddTag({ workIds, ...choice.tag })
  ).catch(explain);
}

// 正式名按宿主的 Unicode White_Space 裁剪，不能用 JS trim 丢掉 U+FEFF。
const trim = (s: string) =>
  s.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, "");
const key = (s: string) => trim(s.normalize("NFKC").toLowerCase());
export function additionInput(text: string) {
  const { namespace } = splitTagInput(text);
  const name = trim(namespace ? text.slice(text.search(/[:：]/u) + 1) : text);
  return {
    namespace,
    name: key(name) ? name : "",
    literal: namespace ? trim(text) : undefined,
  };
}

export function matchReason(row: TagCandidate) {
  const aliases = new Set(row.usage.aliases.map((a) => a.pattern));
  return [
    ...(row.matchedExactName
      ? ["正式名相同"]
      : row.matchedName
        ? ["正式名"]
        : []),
    ...row.matchedAliases.map(
      (n) => (aliases.has(n) ? "模糊关键词" : "其他名字") + " · " + n,
    ),
    ...row.matchedRawTags.map((n) => "原词 · " + n),
    ...row.matchedTranslations.map((n) => "译名 · " + n),
  ].join("　");
}

export function validChoice({ selection, usage: { tag } }: TagCandidate) {
  return (
    !!selection?.token &&
    selection.tagId === tag.id &&
    selection.namespace === tag.namespace &&
    selection.name === tag.name
  );
}

// 这是确认前的冲突证据，完整写法还按整条提示判重，必须保留目标原名。
const caption = (t: Pick<TagDto, "namespace" | "name">) =>
  tagNames[t.namespace] + " · " + t.name;

// 按需查，不在逐字补全时加载规则。全部 11 类相同规范名排在第一页最前。
// 另核全量别名和本库原词，覆盖无正式目标及排在后页的规则。
export async function inspectCreation(name: string, alternate?: string) {
  const read = (query: string) =>
    commands.tagsCandidates({
      namespace: null,
      query,
      cursor: null,
      limit: 200,
    });
  const [alternative, primary, aliases, vocabulary] = await Promise.all([
    alternate ? read(alternate) : undefined,
    read(name),
    commands.tagAliasesList(),
    commands.localVocabulary({ libraryUid: boundLibrary().libraryUid }),
  ]);
  function conflicts(name: string, page: TagCandidatePage) {
    const normalized = key(name);
    const same = (s: string) => key(s) === normalized;
    const formal = page.items
      .filter((row) => row.matchedExactName)
      .map(({ usage: { tag } }) => tag);
    const rules = aliases.filter((a) => same(a.pattern));
    const originals = vocabulary.rows.filter(
      (t) =>
        same(t.rawTag) ||
        same(t.rawTag.slice(t.rawTag.indexOf(":") + 1)) ||
        same(t.name) ||
        (t.translation && same(t.translation)),
    );
    const other = page.items
      .filter((row) =>
        row.matchedAliases.some(
          (n) => same(n) && !row.usage.aliases.some((a) => a.pattern === n),
        ),
      )
      .map((row) => row.usage.tag);
    const warnings = [
      ...formal.map((t) => "已有同名标签 · " + caption(t)),
      ...rules.map((a) =>
        a.namespace && a.name
          ? "已有模糊关键词指向 " +
            caption({ namespace: a.namespace, name: a.name })
          : "已有忽略规则 · " + a.pattern,
      ),
      ...other.map((t) => "也是其他写法 · " + caption(t)),
      ...originals.map(
        (t) =>
          "原词或译名 · " +
          t.rawTag +
          (t.status === "blocked" ? "（已屏蔽）" : "") +
          (t.target && ["known", "mapped"].includes(t.status)
            ? " · " + caption(t.target)
            : t.status === "blocked"
              ? ""
              : " · 待核实"),
      ),
    ];
    // 不比较新签发的 token、作品数等与冲突无关的字段。
    const identity = ({ id, namespace, name }: TagDto) => [id, namespace, name];
    const stamp = JSON.stringify([
      formal.map(identity),
      rules,
      other.map(identity),
      originals.map((t) => [
        t.rawTag,
        t.name,
        t.translation,
        t.status,
        t.target && identity(t.target),
      ]),
    ]);
    return { formal, warnings, stamp };
  }
  const check = conflicts(name, primary);
  if (!alternative || !alternate) return check;
  const other = conflicts(alternate, alternative);
  return {
    formal: check.formal,
    warnings: [
      ...check.warnings,
      ...other.warnings
        .filter((w) => !check.warnings.includes(w))
        .map((w) => "「" + alternate + "」" + w),
    ],
    stamp: JSON.stringify([check.stamp, other.stamp]),
  };
}
