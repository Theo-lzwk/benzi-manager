import { useLayoutEffect, useRef, useState } from "react";
import {
  commands,
  toIpcError,
  type TagAliasDto,
  type TagAliasUpsertArgs,
  type TagDto,
  type TagNamespace,
} from "../../ipc";
import { useFeedback } from "../../state/feedback";
import { displayTagName, normalizeTag, tagNames } from "../detail/tagNames";
import { tagRuleError } from "./tagRuleErrors";

function aliasChanged(original: TagAliasDto, current?: TagAliasDto) {
  return (
    !current ||
    current.pattern !== original.pattern ||
    current.namespace !== original.namespace ||
    current.name !== original.name
  );
}

// 同分类按归一化名称排序，精确匹配必在前缀首位。别名组命中不代表正式名称相同。
export async function exactTag(namespace: TagNamespace, name: string) {
  const [candidate] = await commands.tagsList({
    namespace,
    prefix: name,
    limit: 1,
  });
  return candidate?.namespace === namespace &&
    normalizeTag(candidate.name) === normalizeTag(name)
    ? candidate
    : undefined;
}

async function checkAlias(
  original?: TagAliasDto,
  draft?: TagAliasUpsertArgs,
  selected?: TagDto,
) {
  const [aliases, owner, target] = await Promise.all([
    commands.tagAliasesList(),
    draft?.namespace && exactTag(draft.namespace, draft.pattern),
    selected && exactTag(selected.namespace, selected.name),
  ]);
  if (
    original &&
    aliasChanged(
      original,
      aliases.find((item) => item.id === original.id),
    )
  )
    return "这条规则已变化，请取消后重新读取。";
  if (!draft) return;
  const pattern = normalizeTag(draft.pattern);
  const duplicate = aliases.find(
    (item) => item.id !== draft.id && normalizeTag(item.pattern) === pattern,
  );
  if (duplicate) {
    return duplicate.namespace
      ? `「${duplicate.pattern}」已经是「${duplicate.name && displayTagName(duplicate.namespace, duplicate.name)} · ${tagNames[duplicate.namespace]}」的模糊关键词，请编辑原规则。`
      : "这个写法已有忽略规则，请编辑原规则。";
  }
  if (draft.namespace && draft.name && pattern === normalizeTag(draft.name))
    return "模糊关键词与标签名称相同，请换个写法。";
  if (owner)
    return `「${displayTagName(owner.namespace, owner.name)}」已是「${tagNames[owner.namespace]}」分类的正式名称。可以为它增加模糊关键词或直接改名。`;
  // 别名写接口只接受分类和名称。提交前发现目标替换，不代替事务校验。
  if (selected && (target?.id !== selected.id || target.name !== selected.name))
    return "目标标签已变化，请重新选择。";
}

// Tag 管理、已有标签快捷入口与名字窗口共用同一份提交保护。读取失败或关闭时不续写。
export function useAliasActions(changed: () => void) {
  const [phase, setPhase] = useState<"checking" | "writing">();
  const [problem, setProblem] = useState("");
  const { report } = useFeedback();
  const pending = useRef<{ writing: boolean } | null>(null);
  useLayoutEffect(
    () => () => {
      pending.current = null;
    },
    [],
  );

  // 弹窗可能在钩子的宿主之前关闭。写入发出后即使尚未重绘，也不能宣称已取消。
  function cancel() {
    if (pending.current?.writing) return false;
    pending.current = null;
    setPhase(undefined);
    return true;
  }

  async function run<T>(
    check: () => Promise<string | undefined>,
    write: () => Promise<T>,
    done: (result: T) => void,
  ) {
    if (pending.current) return;
    const current = { writing: false };
    pending.current = current;
    setPhase("checking");
    setProblem("");
    try {
      const issue = await check();
      if (pending.current !== current) return;
      if (issue) {
        setProblem(issue);
        return;
      }
      current.writing = true;
      setPhase("writing");
      const result = await write();
      if (pending.current !== current) return;
      done(result);
      changed();
    } catch (error) {
      if (pending.current !== current) return;
      const failure = toIpcError(tagRuleError(error));
      if (failure.code === "conflict")
        setProblem(
          failure.detail ??
            "这个写法与已有标签或规则冲突，请查找已有标签或编辑原规则。",
        );
      else report(failure);
    } finally {
      if (pending.current === current) {
        pending.current = null;
        setPhase(undefined);
      }
    }
  }

  function save(
    draft: TagAliasUpsertArgs,
    selected: TagDto | undefined,
    original: TagAliasDto | undefined,
    done: (alias: TagAliasDto) => void,
  ) {
    void run(
      () => checkAlias(original, draft, selected),
      () => commands.tagAliasesUpsert(draft),
      done,
    );
  }

  function remove(original: TagAliasDto, done: () => void) {
    void run(
      () => checkAlias(original),
      () => commands.tagAliasesDelete({ id: original.id }),
      done,
    );
  }

  return {
    busy: !!phase,
    cancel,
    status:
      phase === "checking"
        ? "正在核对模糊关键词，可以取消。"
        : phase === "writing"
          ? "正在写入，暂时无法取消。"
          : "",
    writing: phase === "writing",
    save,
    remove,
    problem,
    clearProblem: () => setProblem(""),
  };
}
