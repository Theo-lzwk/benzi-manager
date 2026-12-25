import { useEffect, useRef, useState } from "react";
import {
  commands,
  EVENTS,
  type UpdateCheckResult,
  type UpdateProgressEvent,
  toIpcError,
} from "../ipc";
import { useIpcEvent } from "../state/useIpcEvent";

// 状态驻留在主框架，切换页面不会中断下载进度或丢失检查结果。
export function useUpdates(automatic = false) {
  const [result, setResult] = useState<UpdateCheckResult>();
  const [action, setAction] = useState<"check" | "install">();
  const [failure, setFailure] = useState<{
    message: string;
    install: boolean;
  }>();
  const [progress, setProgress] = useState<UpdateProgressEvent>();
  const checked = useRef(false);
  const busy = useRef(false);
  useIpcEvent(EVENTS.updateProgress, setProgress);
  async function check(silent = false) {
    if (busy.current) return;
    busy.current = true;
    checked.current = true;
    setAction("check");
    setFailure(undefined);
    try {
      setResult(await commands.appUpdateCheck());
    } catch (e) {
      if (!silent)
        setFailure({
          message: "检查更新失败：" + toIpcError(e).message,
          install: false,
        });
    } finally {
      busy.current = false;
      setAction(undefined);
    }
  }
  useEffect(() => {
    if (!automatic || checked.current) return;
    const timer = setTimeout(() => {
      if (!checked.current) void check(true);
    }, 3000);
    return () => clearTimeout(timer);
  }, [automatic]);
  async function install() {
    if (busy.current) return;
    busy.current = true;
    setProgress(undefined);
    setFailure(undefined);
    setAction("install");
    try {
      await commands.appUpdateInstall();
    } catch (e) {
      setFailure({
        message: "安装更新失败：" + toIpcError(e).message,
        install: true,
      });
    } finally {
      busy.current = false;
      setAction(undefined);
    }
  }
  return { result, action, failure, progress, check, install };
}

function size(bytes: number) {
  return bytes < 1048576
    ? (bytes / 1024).toFixed(1) + " KB"
    : (bytes / 1048576).toFixed(1) + " MB";
}

export function UpdateView({
  result,
  action,
  failure,
  progress,
  check,
  install,
  blocked,
}: ReturnType<typeof useUpdates> & { blocked?: boolean }) {
  const available = result?.status === "available";
  const percent = progress?.total
    ? Math.min(100, Math.floor((progress.downloaded * 100) / progress.total))
    : undefined;
  return (
    <div className="software-update" aria-live="polite">
      {action === "install" ? (
        <div className="update-progress">
          {progress?.phase === "installing" ? (
            <span>正在校验签名并安装，完成后将自动重启…</span>
          ) : (
            <>
              <progress aria-label="下载进度" max={100} value={percent} />
              <span>
                正在下载… {percent !== undefined && percent + "% "}
                {size(progress?.downloaded ?? 0)}
                {progress?.total ? " / " + size(progress.total) : ""}
              </span>
            </>
          )}
        </div>
      ) : available && !action && !failure ? (
        <div className="update-card">
          <strong>发现新版本 v{result.version}</strong>
          {result.date && <span>发布日期 {result.date.slice(0, 10)}</span>}
          {result.body && <p>{result.body}</p>}
          {result.installMode === "portable" && (
            <span>当前为便携版，点击更新将启动正式安装程序</span>
          )}
          <div className="update-row">
            <button type="button" onClick={() => void check()}>
              重新检查
            </button>
            <button
              className="primary"
              type="button"
              onClick={() => void install()}
            >
              下载并安装
            </button>
          </div>
        </div>
      ) : (
        <div className="update-row">
          {action === "check" ? (
            <span>正在检查…</span>
          ) : failure ? (
            <>
              <span role="alert">{failure.message}</span>
              <button
                type="button"
                onClick={() => void (failure.install ? install() : check())}
              >
                重试
              </button>
            </>
          ) : (
            <span>
              {result
                ? "已是最新版本（v" + result.currentVersion + "）"
                : "未检查"}
            </span>
          )}
          {(!failure || failure.install) && (
            <button
              type="button"
              disabled={!!action}
              onClick={() => void check()}
            >
              {blocked ? "立即检查更新并升级" : "检查更新"}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
export function UpdateSection() {
  const updates = useUpdates();
  return <UpdateView {...updates} />;
}
