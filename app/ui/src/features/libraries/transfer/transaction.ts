import { exportPreferences } from "../../../app/backupPreferences";
import {
  commands,
  toIpcError,
  type PartitionRequest,
  type PartitionDecision,
} from "../../../ipc";
import { desktop, freezeDesktop, matchesContext } from "../../../ipc/desktop";
import { displayName } from "../catalog";
import { preparePreview, withDeparture } from "../../../state/departure";

function expired(): never {
  throw new Error("资料库或备份已变化，请重新预览");
}

async function snapshot() {
  const { context } = desktop();
  const index = await commands.librariesList();
  if (
    context === null
      ? index.context !== null
      : !matchesContext(context, index.context)
  )
    expired();
  const entry = index.libraries.find(
    (lib) => lib.libraryUid === context?.libraryUid,
  );
  if (context && entry?.dataGeneration !== context.dataGeneration) expired();
  return {
    revision: index.revision,
    uid: context?.libraryUid ?? null,
    current: entry ? displayName(entry, index) : null,
    works: entry?.workCount ?? null,
  };
}

export async function previewTransfer(request: PartitionRequest) {
  if (!(await preparePreview())) return undefined;
  const source = await snapshot();
  const replacedRoots =
    request.mode === "restore" ? await commands.rootsList() : null;
  const preview = await commands.partitionPreview(request);
  const target = request.mode === "copy" ? null : source.uid;
  if (
    preview.mode !== request.mode ||
    preview.targetUid !== target ||
    (request.mode !== "copy" &&
      (!target ||
        (preview.originalUid !== null && preview.originalUid !== target))) ||
    (request.mode === "split" && !preview.originalUid) ||
    preview.name !== request.name
  )
    expired();
  return { source, preview, path: request.path, replacedRoots };
}

export type Plan = NonNullable<Awaited<ReturnType<typeof previewTransfer>>>;

export async function restartTransfer(
  { source, preview }: Plan,
  decisions: PartitionDecision[],
  claimLegacy: boolean,
) {
  return withDeparture(
    async () => {
      const current = await snapshot();
      if (
        source.revision !== current.revision ||
        source.uid !== current.uid ||
        source.current !== current.current ||
        (preview.mode === "restore" && source.works !== current.works)
      )
        expired();
      if (preview.mode === "restore")
        await commands.backupPreferences(exportPreferences());
      // 备份回执需要活跃的本库。之后只允许窗口命令，失败才恢复旧页面。
      const resume = freezeDesktop();
      try {
        const ticket = await commands.partitionConfirm({
          token: preview.token,
          confirmed: true,
          decisions,
          targetUid: preview.targetUid,
          claimLegacy,
        });
        await commands.partitionRestart(ticket);
      } catch (error) {
        resume();
        throw error;
      }
    },
    { requirePreview: true },
  );
}

export function failureMessage(error: unknown) {
  const problem = toIpcError(error);
  return error instanceof Error
    ? error.message
    : problem.detail || problem.message;
}
