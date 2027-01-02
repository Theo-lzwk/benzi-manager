import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  commands,
  type RemoteGrantDto,
  type RemoteLibraryDto,
  type RemotePermissionsDto,
  type RemoteSessionDto,
} from "../ipc";
import { changeRemoteAccess } from "./RemoteAccessChange";

function sameLibrary(library: RemoteLibraryDto, grant: RemoteGrantDto) {
  return (
    library.libraryUid === grant.libraryUid &&
    library.dataGeneration === grant.dataGeneration
  );
}

function libraryName(
  snapshot: RemotePermissionsDto,
  library: RemoteLibraryDto,
) {
  return snapshot.libraries.some(
    (l) => l !== library && l.name === library.name,
  )
    ? library.name + " · " + library.libraryUid.slice(-8)
    : library.name;
}

export function grantSummary(
  snapshot: RemotePermissionsDto,
  device?: RemoteSessionDto,
) {
  const grants = device
    ? snapshot.sessions.find((s) => s.sessionId === device.id)?.grants
    : snapshot.defaults;
  if (!grants) return "设备状态已变化，请刷新";
  return (
    grants
      .map((g) => {
        const library = snapshot.libraries.find((l) => sameLibrary(l, g));
        if (!library) return "失效授权";
        const admin = device?.role !== "reader" && g.role === "admin";
        return (
          libraryName(snapshot, library) + (admin ? "（管理员）" : "（只读）")
        );
      })
      .join("、") || "未分享任何资料库"
  );
}

export interface PermissionTarget {
  snapshot: RemotePermissionsDto;
  device?: RemoteSessionDto;
}

export function PermissionDialog({
  target,
  current,
  close,
  saved,
}: {
  target: PermissionTarget;
  current?: RemotePermissionsDto;
  close: () => void;
  saved: () => void;
}) {
  // 保留打开时的库代次和修订号，后台刷新不得将草稿套到新授权上。
  const { snapshot, device } = target;
  const initial = device
    ? snapshot.sessions.find((s) => s.sessionId === device.id)?.grants
    : snapshot.defaults;
  const guest = device?.role === "reader";
  const [draft, setDraft] = useState(() =>
    snapshot.libraries.map(
      (l) => initial?.find((g) => sameLibrary(l, g))?.role,
    ),
  );
  function setRole(index: number, role: RemoteGrantDto["role"] | undefined) {
    setDraft(draft.map((r, i) => (i === index ? role : r)));
  }
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  const stale =
    !initial ||
    current?.revision !== snapshot.revision ||
    (device && !current.sessions.some((s) => s.sessionId === device.id));
  const title = device ? "设备授权" : "默认授权";
  const grants: RemoteGrantDto[] = [];
  snapshot.libraries.forEach(({ libraryUid, dataGeneration }, i) => {
    const role = draft[i];
    if (role)
      grants.push({
        libraryUid,
        dataGeneration,
        role: guest ? "reader" : role,
      });
  });
  async function save() {
    if (busy || stale || failed) return;
    setBusy(true);
    try {
      await changeRemoteAccess(() =>
        commands.remotePermissionsSet({
          revision: snapshot.revision,
          sessionId: device?.id ?? null,
          grants,
        }),
      );
      saved();
    } catch {
      setFailed(true);
      setBusy(false);
    }
  }
  return createPortal(
    <dialog
      ref={ref}
      aria-label={title}
      className="devices-dialog"
      onCancel={(event) => {
        event.preventDefault();
        if (!busy) close();
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.stopPropagation();
          event.preventDefault();
          if (!busy) close();
        }
      }}
      onClick={(event) => {
        if (event.target === event.currentTarget && !busy) close();
      }}
    >
      <div className="modal-content">
        <h2>{title}</h2>
        <p className="dialog-message">
          {device
            ? `${device.deviceName} · ${guest ? "访客只读" : "管理员"}。保存后立即生效。取消勾选会撤回对应库的访问权，设备仍保持登录。移除设备才会注销，重新登录将使用默认授权。`
            : "仅用于新登录和扫码配对，已登录设备的权限不变。访客始终只读，新建资料库不会自动分享。"}
        </p>
        {snapshot.libraries.length ? (
          <ul className="devices-list">
            {snapshot.libraries.map((library, i) => {
              const name = libraryName(snapshot, library);
              const role = draft[i];
              return (
                <li className="device-card" key={library.libraryUid}>
                  <label className="close-remember">
                    <input
                      type="checkbox"
                      checked={!!role}
                      disabled={busy || stale || failed}
                      onChange={() => setRole(i, role ? undefined : "reader")}
                    />
                    {name}
                  </label>
                  {role ? (
                    <select
                      aria-label={name + " 权限"}
                      value={guest ? "reader" : role}
                      disabled={guest || busy || stale || failed}
                      onChange={(e) =>
                        setRole(
                          i,
                          e.target.value === "admin" ? "admin" : "reader",
                        )
                      }
                    >
                      <option value="reader">只读</option>
                      {!guest && <option value="admin">管理员</option>}
                    </select>
                  ) : (
                    <span className="muted">未分享</span>
                  )}
                </li>
              );
            })}
          </ul>
        ) : (
          <p>暂无可分享的资料库，请先在资料库管理中添加。</p>
        )}
        <p className="dialog-message">
          {grants.length ? `已选择 ${grants.length} 个库` : "未分享任何资料库"}{" "}
          · 保存后旧配对码失效，服务运行且所选角色可用时自动换码。
        </p>
        {!busy && (failed || stale) && (
          <p role="alert">
            {failed ? "无法确认保存结果" : "授权或设备状态已变化"}
            ，请关闭后刷新并重新核对。
          </p>
        )}
        <div className="dialog-actions">
          <button
            className="danger"
            disabled={busy || stale || failed || !grants.length}
            onClick={() => setDraft(draft.map(() => undefined))}
          >
            清空授权
          </button>
          <button disabled={busy} onClick={close}>
            取消
          </button>
          <button
            className="primary"
            disabled={
              busy ||
              stale ||
              failed ||
              (!snapshot.libraries.length && !initial?.length)
            }
            onClick={() => void save()}
          >
            保存授权
          </button>
        </div>
      </div>
    </dialog>,
    document.body,
  );
}
