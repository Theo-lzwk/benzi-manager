import type {
  LocalImportStatus,
  ReadingCandidate,
  ReadingConfigureArgs,
  ReadingOutcome,
  ReadingSettings,
  ReadingSnapshot,
  ReadingSubmitArgs,
  SuggestionDto,
  TagDto,
  WorkTagDto,
} from "../ipc";

// 浏览器预览只模拟合成作品的内容分类，复用原有的作品、正式标签和待选存储。
export function createReadingMock(data: {
  local: () => LocalImportStatus;
  formal: (work: number) => WorkTagDto[];
  tags: Map<number, TagDto>;
  pending: Map<number, SuggestionDto[]>;
  vetoes: Map<number, Set<number>>;
  add: (work: number, name: string, automatic: boolean) => number;
  updated: (work?: number) => void;
  fail: (code: "invalid_argument" | "conflict", message: string) => never;
}) {
  let mode: ReadingSettings["mode"] = "learning";
  let authorized: ReadingSettings["authorized"] = [];
  let revision = 1,
    blockId = 0;
  const ignored = new Set<string>();
  const blocks = new Map<number, ReadingSettings["blocks"][number]>();
  const choices = new Map<number, Set<number>>();
  const favorites = new Set<number>(),
    silenced = new Set<number>();
  const receipts = new Map<string, string>();
  const prompts = new Map<
    string,
    { work: number; tags: number[]; revision: string }
  >();
  const invalid = () => data.fail("invalid_argument", "示例操作无效");
  const stale = () => data.fail("conflict", "示例标签已变化，请重读");

  function settings(replay = false): ReadingSettings {
    const { enabled, rules } = data.local();
    return {
      revision: String(revision),
      mode,
      authorized: [...authorized],
      rules: enabled ? { ...rules } : null,
      replay,
      blocks: Array.from(blocks.values(), (b) => ({ ...b })),
      targets: Array.from(choices).flatMap(([tag, works]) => {
        const item = data.tags.get(tag);
        return item
          ? [
              {
                tag,
                namespace: item.namespace,
                name: item.name,
                favorite: favorites.has(tag),
                silenced: silenced.has(tag),
                works: works.size,
              },
            ]
          : [];
      }),
    };
  }
  function replay(
    args: ReadingSubmitArgs | ReadingConfigureArgs,
    current: string,
  ) {
    const saved = receipts.get(args.operationId);
    if (saved && saved !== JSON.stringify(args)) stale();
    if (!saved && args.revision !== current) stale();
    return !!saved;
  }
  function commit(args: ReadingSubmitArgs | ReadingConfigureArgs) {
    receipts.set(args.operationId, JSON.stringify(args));
    data.updated("workId" in args ? args.workId : undefined);
  }
  function configure(args: ReadingConfigureArgs) {
    if (replay(args, String(revision))) return settings(true);
    const { command } = args;
    switch (command.kind) {
      case "configure": {
        const rules = settings().rules;
        if (
          command.authorized.some(
            (key) =>
              command.mode === "manual" ||
              !rules ||
              !(key in rules) ||
              rules[key as keyof typeof rules] !== "auto",
          )
        )
          invalid();
        mode = command.mode;
        authorized = [...command.authorized];
        break;
      }
      case "favorite":
        if (!data.tags.has(command.tag)) invalid();
        if (!choices.has(command.tag)) choices.set(command.tag, new Set());
        if (command.value) favorites.add(command.tag);
        else favorites.delete(command.tag);
        break;
      case "unblock":
        if (!blocks.delete(command.id)) invalid();
        break;
      default:
        invalid();
    }
    commit(args);
    return settings();
  }
  function get(workId: number): ReadingSnapshot {
    const formal = data.formal(workId).map(({ tag, source, confirmed }) => ({
      id: tag.id,
      name: tag.name,
      namespace: tag.namespace,
      source,
      confirmed,
    }));
    const { enabled, rules } = data.local();
    const candidates: ReadingCandidate[] = [];
    if (enabled && rules.content !== "skip") {
      for (const name of ["旅行", "摄影", "露营", "示例主题"]) {
        const targetId =
          [...data.tags.values()].find(
            (t) => t.namespace === "content" && t.name === name,
          )?.id ?? null;
        if (
          ignored.has(workId + ":" + name) ||
          [...blocks.values()].some((b) => b.key === name) ||
          (targetId !== null &&
            (formal.some((t) => t.id === targetId) ||
              data.vetoes.get(workId)?.has(targetId)))
        )
          continue;
        const eligible =
          mode !== "manual" &&
          rules.content === "auto" &&
          authorized.includes("content") &&
          targetId !== null &&
          favorites.has(targetId);
        candidates.push({
          id: "sample-" + name,
          namespace: "content",
          name,
          targetId,
          rawTags: [name],
          pendingIds: (data.pending.get(workId) ?? [])
            .filter((p) => p.namespace === "content" && p.name === name)
            .map((p) => p.id),
          state: eligible ? "eligible" : "manual",
          reason: "",
          actions: ["add", "addAndFavorite", "ignore", "block"],
          singleOnly: false,
        });
      }
    }
    return {
      workId,
      revision: String(revision),
      mode,
      formal,
      candidates,
      remaining: candidates.length,
      suggestions: (data.pending.get(workId) ?? []).filter(
        (p) =>
          !candidates.some((c) => c.pendingIds.includes(p.id)) &&
          !(
            p.namespace === "content" &&
            [...blocks.values()].some((b) => b.key === p.name)
          ),
      ),
      counts: candidates.length ? { content: candidates.length } : {},
      canAutomatic: candidates.some((c) => c.state === "eligible"),
      status: enabled ? "ready" : "disabled",
      issues: [],
    };
  }
  function submit(args: ReadingSubmitArgs): ReadingOutcome {
    const { action, workId } = args;
    const snapshot = get(workId);
    if (replay(args, snapshot.revision))
      return { snapshot, applied: "replay", prompts: [] };
    const offered: number[] = [];
    if (action.kind === "respond") {
      const issued = prompts.get(action.original);
      if (
        !issued ||
        issued.work !== workId ||
        issued.revision !== snapshot.revision ||
        !issued.tags.includes(action.tag)
      )
        return invalid();
      if (action.answer === "favorite") favorites.add(action.tag);
      if (action.answer === "never") silenced.add(action.tag);
    } else {
      const auto = action.kind === "automatic";
      const items = snapshot.candidates.filter((c) =>
        auto ? c.state === "eligible" : action.ids.includes(c.id),
      );
      if (
        !items.length ||
        (!auto &&
          (items.length !== action.ids.length ||
            items.some((c) => !c.actions.includes(action.action))))
      )
        return invalid();
      for (const item of items) {
        if (!auto && action.action === "block") {
          blocks.set(++blockId, {
            id: blockId,
            tag: item.targetId,
            namespace: "content",
            key: item.name,
          });
        } else if (!auto && action.action === "ignore") {
          ignored.add(workId + ":" + item.name);
        } else {
          const tag = data.add(workId, item.name, auto);
          if (!auto) {
            const works = choices.get(tag) ?? new Set<number>();
            works.add(workId);
            choices.set(tag, works);
            if (action.action === "addAndFavorite") favorites.add(tag);
            else if (
              mode === "learning" &&
              works.size === 3 &&
              !favorites.has(tag) &&
              !silenced.has(tag)
            )
              offered.push(tag);
          }
        }
        if (item.pendingIds.length) {
          const rest = data.pending
            .get(workId)
            ?.filter((p) => !item.pendingIds.includes(p.id));
          if (rest?.length) data.pending.set(workId, rest);
          else data.pending.delete(workId);
        }
      }
    }
    commit(args);
    const result = get(workId);
    if (offered.length)
      prompts.set(args.operationId, {
        work: workId,
        tags: [...offered],
        revision: result.revision,
      });
    return { snapshot: result, applied: "committed", prompts: offered };
  }
  return {
    get,
    submit,
    settings,
    configure,
    changed() {
      revision++;
    },
    remove(work: number, tag: number) {
      choices.get(tag)?.delete(work);
    },
  };
}
