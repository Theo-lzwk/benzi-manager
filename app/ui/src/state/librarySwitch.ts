import { commands, isIpcError, type IpcError, type SwitchTicket } from "../ipc";
import {
  desktop,
  documentClosed,
  freezeDesktop,
  retireDesktop,
  validLibraryUid,
} from "../ipc/desktop";
import { finishWrites } from "./pendingWrites";

let latest = 0;
let committing = false;
let queue = Promise.resolve();
const backoffMs = [40, 80, 160, 240, 320, 400, 500, 600];

// 原生模态框不继承 body.inert。进度写回期间也要阻止阅读器点击、滚轮和快捷键。
export function pauseInput() {
  const previous = document.activeElement;
  const elements = [
    document.body,
    ...document.querySelectorAll<HTMLElement>("dialog[open]"),
  ].filter((element) => !element.inert);
  for (const element of elements) element.inert = true;
  return () => {
    if (documentClosed.aborted) return;
    for (const element of elements) element.inert = false;
    if (
      previous instanceof HTMLElement &&
      previous.isConnected &&
      document.activeElement === document.body
    )
      previous.focus({ preventScroll: true });
  };
}

// 调用者先处理未保存的草稿、阅读进度和现场。false 表示用户取消。
// 准备前可连续选择；提交已经发出时，必须等宿主给出明确结果。
export function switchLibrary(
  libraryUid: string,
  save: (current: () => boolean) => Promise<boolean>,
  signal?: AbortSignal,
): Promise<boolean> {
  if (!validLibraryUid(libraryUid))
    return Promise.reject(new Error("目标资料库身份无效"));
  if (committing)
    return Promise.reject({
      code: "busy",
      message: "正在提交资料库切换",
      detail: null,
      retryable: true,
    } satisfies IpcError);
  const request = ++latest;
  const current = () =>
    request === latest && !signal?.aborted && !documentClosed.aborted;
  const run = async () => {
    if (!current() || desktop().context?.libraryUid === libraryUid)
      return false;
    // 同步失焦可能刚刚触发保存。即使现场保存本身要等待用户，也不能漏掉先前队列的失败。
    const [writes, saved] = await Promise.allSettled([
      finishWrites(),
      save(current),
    ]);
    if (writes.status === "rejected") throw writes.reason;
    if (saved.status === "rejected") throw saved.reason;
    if (!saved.value || !current()) return false;
    const html = document.documentElement;
    const resumeInput = pauseInput();
    let resume: (() => void) | undefined;
    let ticket: SwitchTicket | undefined;
    try {
      await finishWrites();
      if (!current()) return false;
      resume = freezeDesktop();
      const prepared = await commands.libraryPrepare({ libraryUid });
      ticket = prepared;
      if (!current()) return false;
      // 提交前遮住旧页和顶层对话框，忙重试期间维持同一画面。取消时原组件仍在。
      html.dataset.opening = "";
      // 封面入队和已经开始的写入可能仍持有旧库。只对尚未发布的 Busy 重试。
      for (let attempt = 0; current(); attempt++) {
        committing = true;
        try {
          await commands.libraryCommit(prepared);
          ticket = undefined;
          try {
            sessionStorage.setItem(
              "benzi.openingTheme",
              html.dataset.theme === "light" ? "light" : "dark",
            );
          } catch {
            // 暂存底色失败不能中断已提交的切换。
          }
          retireDesktop();
          window.location.reload();
          return true;
        } catch (error) {
          if (
            !isIpcError(error) ||
            error.code !== "busy" ||
            attempt >= backoffMs.length
          )
            throw error;
        } finally {
          committing = false;
        }
        await new Promise((resolve) =>
          window.setTimeout(resolve, backoffMs[attempt]),
        );
      }
      return false;
    } finally {
      try {
        if (ticket) await commands.libraryCancel(ticket);
      } finally {
        if (!documentClosed.aborted) {
          resume?.();
          delete html.dataset.opening;
          resumeInput();
        }
      }
    }
  };
  const result = queue.then(run);
  queue = result.then(
    () => {},
    () => {},
  );
  return result;
}
