import {
  commands,
  type DesktopLibraries,
  type DesktopLibrary,
  type LibraryDetachPreview,
  type IpcError,
  toIpcError,
} from "../../ipc";
import {
  desktop,
  documentClosed,
  freezeDesktop,
  matchesContext,
  retireDesktop,
  validLibraryUid,
} from "../../ipc/desktop";
import { switchWithDeparture } from "../../state/departure";

export const iconLabels = {
  book: "书架",
  series: "系列",
  article: "文档",
  image: "画册",
  star: "星标",
  heart: "喜爱",
  folder: "文件夹",
};
export const presets = { doujin: "本子", manga: "漫画", ebook: "电子书" };

export function sameName(left: string, right: string) {
  return (
    left.trim().normalize("NFKC").toLowerCase() ===
    right.trim().normalize("NFKC").toLowerCase()
  );
}

export function displayName(item: DesktopLibrary, list: DesktopLibraries) {
  const { displayName: name, preset } = item.appearance;
  if (
    !list.libraries.some(
      (other) =>
        other.libraryUid !== item.libraryUid &&
        sameName(name, other.appearance.displayName),
    )
  )
    return name;
  const index = list.libraries.findIndex(
    (entry) => entry.libraryUid === item.libraryUid,
  );
  return "第 " + (index + 1) + " 项 · " + presets[preset] + " · " + name;
}

export function verifyCatalog(list: DesktopLibraries) {
  const { context } = desktop();
  if (
    !Array.isArray(list?.libraries) ||
    new Set(list.libraries.map((entry) => entry?.libraryUid)).size !==
      list.libraries.length ||
    list.libraries.some((entry) => !validLibraryUid(entry?.libraryUid)) ||
    (context ? !matchesContext(context, list.context) : list.context !== null)
  )
    throw {
      code: "conflict",
      message: "资料库列表与当前窗口不匹配",
      detail: null,
      retryable: false,
    } satisfies IpcError;
  return list;
}

export async function loadCatalog() {
  try {
    return { list: verifyCatalog(await commands.librariesList()) };
  } catch (error) {
    return { error: toIpcError(error) };
  }
}

export function summary({ offline, unavailable, workCount }: DesktopLibrary) {
  if (unavailable) return "暂不可用";
  const count =
    workCount == null
      ? "数量未知"
      : workCount === "0"
        ? "空库"
        : workCount + " 部";
  return offline ? "离线 · 索引 " + count : count;
}

const nextRoots = "benzi.nextRoots";
export function requestedRoots() {
  try {
    return (
      !!desktop().context &&
      sessionStorage.getItem(nextRoots) === desktop().context?.libraryUid
    );
  } catch {
    return false;
  }
}
export function forgetRoots() {
  try {
    sessionStorage.removeItem(nextRoots);
  } catch {
    /* 存储不可用时不自动跳转 */
  }
}

export async function openRoots(uid: string) {
  sessionStorage.setItem(nextRoots, uid);
  try {
    if (await switchWithDeparture(uid)) return;
  } finally {
    if (!documentClosed.aborted) forgetRoots();
  }
}

const noticeKey = "benzi.detachNotice";
export function takeDetachNotice() {
  try {
    const notice = sessionStorage.getItem(noticeKey);
    sessionStorage.removeItem(noticeKey);
    return notice;
  } catch {
    return null;
  }
}

function refreshDocument(notice: string) {
  try {
    sessionStorage.setItem(noticeKey, notice);
  } catch {
    /* 仍须立即退出已失效文档 */
  }
  document.body.inert = true;
  document.body.style.visibility = "hidden";
  retireDesktop();
  window.location.reload();
}

// 即使解除途中出错，停服动作也可能已经使本窗口退回未选库状态。
export async function detach(
  preview: LibraryDetachPreview,
  confirmed: boolean,
) {
  const resume = confirmed && preview.current ? freezeDesktop() : undefined;
  try {
    return await detachAndCheck(preview, confirmed);
  } finally {
    resume?.();
  }
}

async function detachAndCheck(
  preview: LibraryDetachPreview,
  confirmed: boolean,
) {
  const { libraryUid, revision, token } = preview;
  const before = desktop().context;
  const retained = "数据和根目录归属已保留，受影响的设备需要重新授权。";
  let failure: IpcError | undefined;
  try {
    await commands.libraryDetach({ libraryUid, revision, token, confirmed });
  } catch (error) {
    failure = toIpcError(error);
  }
  if (confirmed) {
    const hint =
      "请等待后台任务结束并释放资料库，再重新预览移除影响。相关设备可能需要重新授权。";
    const result = failure
      ? failure.message + "。" + hint
      : "已从列表移除「" + preview.displayName + "」。" + retained;
    try {
      const after = await commands.windowBootstrap();
      if (
        after.fault ||
        (before
          ? !matchesContext(before, after.context)
          : after.context !== null) ||
        (!failure && preview.current)
      ) {
        refreshDocument(result);
        return;
      }
    } catch {
      refreshDocument(result);
      return;
    }
    if (failure) throw { ...failure, message: result };
    return result;
  }
  if (failure) throw failure;
}
