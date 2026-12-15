import { useEffect, useState } from "react";
import {
  commands,
  toIpcError,
  type PageInfo,
  type ProgressArgs,
  type PageCopyResult,
} from "../../ipc";
import { call } from "../../ipc/runtime";
import { copyDirectory } from "../../state/uiPrefs";

export function usePageInfo(editionId: number, page: number, rev?: string) {
  const [result, set] = useState<{
    editionId: number;
    page: number;
    rev: string;
    info?: PageInfo;
    error?: string;
  }>();
  useEffect(() => {
    if (rev === undefined) return;
    let active = true;
    void commands.pagesInfo({ editionId, page }).then(
      (info) => {
        if (active) set({ editionId, page, rev, info });
      },
      (e: unknown) => {
        if (active) set({ editionId, page, rev, error: toIpcError(e).message });
      },
    );
    return () => {
      active = false;
    };
  }, [editionId, page, rev]);
  return result?.editionId === editionId &&
    result.page === page &&
    result.rev === rev
    ? result
    : undefined;
}

export function ImageInfo({
  result,
  stage,
}: {
  result: ReturnType<typeof usePageInfo>;
  stage: React.RefObject<HTMLDivElement | null>;
}) {
  const info = result?.info;
  const [image, setImage] = useState<HTMLImageElement | null>(null);
  useEffect(() => {
    const el = stage.current!;
    const update = () =>
      setImage(
        el.querySelector<HTMLImageElement>(".viewer-page:first-child img"),
      );
    const observer = new MutationObserver(update);
    observer.observe(el, { childList: true, subtree: true });
    update();
    return () => observer.disconnect();
  }, [stage]);
  return (
    <section className="viewer-info viewer-glass" aria-label="图像信息">
      <strong>图像信息</strong>
      {info ? (
        <dl>
          <dt>文件名</dt>
          <dd>{info.name}</dd>
          <dt>格式</dt>
          <dd>{info.format}</dd>
          <dt>尺寸</dt>
          <dd>
            {image?.naturalWidth
              ? `${image.naturalWidth} × ${image.naturalHeight}`
              : "—"}
          </dd>
          <dt>文件大小</dt>
          <dd>{info.bytes.toLocaleString()} 字节</dd>
          <dt>修改时间</dt>
          <dd>
            {info.modifiedAt === null
              ? "—"
              : new Date(info.modifiedAt).toLocaleString()}
          </dd>
        </dl>
      ) : (
        (result?.error ?? "正在读取…")
      )}
    </section>
  );
}

async function copyImage(image: HTMLImageElement | null) {
  if (!image?.naturalWidth) throw new Error("页面尚未加载");
  const canvas = document.createElement("canvas");
  canvas.width = image.naturalWidth;
  canvas.height = image.naturalHeight;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("无法创建画布");
  context.drawImage(image, 0, 0);
  const png = await new Promise<Blob>((resolve, reject) =>
    canvas.toBlob(
      (blob) => (blob ? resolve(blob) : reject(new Error("无法转换图片"))),
      "image/png",
    ),
  );
  await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
}
type Notice = { message: string; duration?: number; copy?: PageCopyResult };
export function usePageActions(
  args: ProgressArgs,
  image: () => HTMLImageElement | null,
) {
  const [notice, setNotice] = useState<Notice>();
  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(
      () => setNotice(undefined),
      notice.duration ?? 5000,
    );
    return () => clearTimeout(timer);
  }, [notice]);
  function failure(e: unknown) {
    const error = toIpcError(e);
    setNotice({
      message:
        error.code === "target_in_library"
          ? "不能复制到资料库里面"
          : e instanceof Error
            ? e.message
            : error.message,
    });
  }
  async function run(action: "reveal" | "clipboard" | "copy") {
    try {
      if (action === "reveal") return await commands.pagesReveal(args);
      if (action === "clipboard") {
        await copyImage(image());
        setNotice({ message: "已复制图片" });
        return;
      }
      const dir = await call<string | null>("plugin:dialog|open", {
        options: {
          directory: true,
          multiple: false,
          defaultPath: copyDirectory(),
        },
      });
      if (!dir) return;
      copyDirectory(dir);
      const copy = await commands.pagesCopyTo({ ...args, dir });
      setNotice({ message: "已复制到 " + dir, copy });
    } catch (e) {
      failure(e);
    }
  }
  const copy = notice?.copy;
  return {
    run,
    notify: (message: string) => setNotice({ message, duration: 2000 }),
    notice: notice && (
      <div className="viewer-notice viewer-glass" role="status">
        {notice.message}
        {copy && (
          <button
            type="button"
            onClick={() => void commands.pagesOpenCopyDir(copy).catch(failure)}
          >
            打开文件夹
          </button>
        )}
      </div>
    ),
  };
}
