import { useState, useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import {
  SettingsGroup,
  SettingsRow,
  SettingsSwitch,
} from "../components/SettingsCards";
import { Icon } from "../components/Icon";
import {
  commands,
  toIpcError,
  type RemoteServerStatus,
  type RemoteSettingsArgs,
  type RemotePairingDto,
  type RemoteSessionDto,
  type QrMatrixDto,
} from "../ipc";
import { useResource } from "../state/useResource";

const tutorial = "跨端访问与远程部署教程";
// 两个桌面入口共用服务端唯一的配对码，请求跨组件挂载串行执行。
let pairingRequests = Promise.resolve();
function Guide({ close }: { close: () => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  return createPortal(
    <dialog
      ref={ref}
      role="dialog"
      aria-modal="true"
      aria-label={tutorial}
      className="remote-guide"
      onCancel={close}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          close();
        }
      }}
      onClick={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <div className="modal-content">
        <h2>{tutorial}</h2>
        <h3>局域网扫码直连</h3>
        <p>
          电脑和手机连接同一
          Wi-Fi，打开跨端访问，选择推荐的局域网地址。用手机相机或安卓客户端扫码配对。首次开启时若
          Windows 防火墙询问，请勾选「专用网络」并允许访问。
        </p>
        <h3>外出远程访问</h3>
        <p>
          推荐在两端安装 Tailscale，加入同一加密私有内网，无需公网 IP
          或路由器端口映射。也可以用 Caddy 或 Nginx 配置 HTTPS
          反向代理。把地址填入「外部访问地址（Base
          URL）」，保存后选择外部地址，刷新二维码并扫码。
        </p>
        <h3>未来的 NAS Docker 部署与手机切服</h3>
        <p>
          跨端服务已独立运行。后续推出 Docker 镜像后，可在 NAS 上全天托管。手机
          App 将记住多台服务器，添加 NAS 地址后即可一键切换。
        </p>
        <div className="dialog-actions">
          <button onClick={close}>知道了</button>
        </div>
      </div>
    </dialog>,
    document.body,
  );
}
function Matrix({ qr }: { qr: QrMatrixDto }) {
  const path = Array.from(qr.modules, (bit, i) =>
    bit === "1"
      ? "M" + (i % qr.size) + " " + Math.floor(i / qr.size) + "h1v1h-1z"
      : "",
  ).join("");
  return (
    <svg
      aria-label="扫码配对二维码"
      role="img"
      width="200"
      height="200"
      viewBox={[-4, -4, qr.size + 8, qr.size + 8].join(" ")}
      shapeRendering="crispEdges"
      style={{ background: "white" }}
    >
      <path fill="black" d={path} />
    </svg>
  );
}
function Pair({ status }: { status: RemoteServerStatus }) {
  const [url, setUrl] = useState(
    () =>
      status.addresses.find((a) => a.recommended)?.url ??
      status.addresses[0]?.url ??
      "",
  );
  const [pair, setPair] = useState<RemotePairingDto>();
  const [refresh, setRefresh] = useState(0);
  const force = useRef(false);
  const [now, setNow] = useState(Date.now);
  const [message, setMessage] = useState("");
  useEffect(() => {
    if (!url) return;
    let active = true;
    // 后端只保留最新配对码，串行请求以免较旧请求最后到达并作废正在显示的码。
    pairingRequests = pairingRequests.then(async () => {
      if (!active) return;
      try {
        const forceRefresh = force.current;
        force.current = false;
        const p = await commands.remotePairingCreate({
          baseUrl: url,
          forceRefresh,
        });
        if (active) {
          setPair(p);
          setNow(Date.now());
        }
      } catch (e) {
        if (active) setMessage(toIpcError(e).message);
      }
    });
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => {
      active = false;
      clearInterval(timer);
    };
  }, [url, refresh]);
  const left = pair ? Math.max(0, Math.ceil((pair.expiresAt - now) / 1000)) : 0;
  function reset(manual = false) {
    force.current = manual;
    setPair(undefined);
    setMessage("");
    setRefresh((x) => x + 1);
  }
  return (
    <SettingsRow
      title="扫码配对"
      description="链接仅可使用一次，5 分钟内有效。请勿转发给他人。"
    >
      <div className="remote-pair">
        <select
          aria-label="配对地址"
          value={url}
          onChange={(e) => {
            setUrl(e.target.value);
            reset();
          }}
        >
          {status.addresses.map((a) => (
            <option key={a.kind + a.url} value={a.url}>
              {a.label}
              {a.recommended ? "（推荐）" : ""} · {a.url}
            </option>
          ))}
        </select>
        {pair &&
          (left ? (
            <>
              <Matrix qr={pair.qr} />
              <span>
                剩余 {Math.floor(left / 60)}:
                {String(left % 60).padStart(2, "0")}
              </span>
            </>
          ) : (
            <span>配对码已过期</span>
          ))}
        <div>
          <button disabled={!url} onClick={() => reset(true)}>
            刷新二维码
          </button>{" "}
          <button
            disabled={!pair || !left}
            onClick={() => {
              if (pair) void copy(pair.pairUrl, setMessage);
            }}
          >
            复制配对链接
          </button>
        </div>
        {message && <span role="status">{message}</span>}
      </div>
    </SettingsRow>
  );
}
async function copy(text: string, report: (s: string) => void) {
  try {
    await navigator.clipboard.writeText(text);
    report("已复制");
  } catch {
    report("无法访问剪贴板");
  }
}
function fields(s: RemoteServerStatus): RemoteSettingsArgs {
  const { enabled, bindMode, port, serverName, externalUrl, trustProxy } = s;
  return {
    enabled,
    bindMode,
    port,
    serverName,
    externalUrl,
    trustProxy,
    newPassword: null,
    revokeSessionsOnPasswordChange: true,
  };
}
export function RemotePanel({
  quick = false,
  status,
  update,
}: {
  status: RemoteServerStatus;
  quick?: boolean;
  update: (s: RemoteServerStatus) => void;
}) {
  // 快捷浮层操作同一份一次性配对码，关闭后重新获取，避免设置页展示已作废的码。
  const [covered, setCovered] = useState(false);
  useEffect(() => {
    if (quick) return;
    function changed(event: Event) {
      setCovered((event as CustomEvent<boolean>).detail);
    }
    window.addEventListener("remote-quick", changed);
    return () => window.removeEventListener("remote-quick", changed);
  }, [quick]);
  const [guide, setGuide] = useState(false);
  const [draft, setDraft] = useState(() => fields(status));
  const [pin, setPin] = useState<{
    value: string;
    regenerated: boolean;
  } | null>(null);
  if (!status.running && pin) setPin(null);
  if (draft.enabled !== status.enabled)
    setDraft({ ...draft, enabled: status.enabled });
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const [version, setVersion] = useState(0);
  const [devices, setDevices] = useState<RemoteSessionDto[]>([]);
  const listVersion = useRef(0);
  async function list() {
    const id = ++listVersion.current;
    try {
      const items = await commands.remoteSessionsList();
      if (id === listVersion.current) setDevices(items);
    } catch (e) {
      setMessage(toIpcError(e).message);
    }
  }
  useEffect(() => {
    void Promise.resolve().then(list);
    if (!status.running) return;
    const timer = setInterval(() => void list(), 15000);
    return () => clearInterval(timer);
  }, [status.running]);
  function edit(p: Partial<RemoteSettingsArgs>) {
    setDraft({ ...draft, ...p });
  }
  async function run(action: () => Promise<void>) {
    setBusy(true);
    setMessage("");
    try {
      await action();
    } catch (e) {
      setMessage(toIpcError(e).message);
    } finally {
      setBusy(false);
    }
  }
  function save(enabled?: boolean) {
    const args =
      enabled === false || quick
        ? { ...fields(status), enabled: enabled ?? status.enabled }
        : {
            ...draft,
            enabled: enabled ?? draft.enabled,
            externalUrl: draft.externalUrl?.trim() || null,
          };
    if (
      !Number.isInteger(args.port) ||
      args.port < 1024 ||
      args.port > 65535 ||
      !args.serverName.trim() ||
      Array.from(args.serverName).length > 64
    ) {
      setMessage("请填写服务名和 1024 至 65535 之间的端口");
      return;
    }
    if (
      args.newPassword &&
      (!args.newPassword.trim() ||
        Array.from(args.newPassword).length < 6 ||
        Array.from(args.newPassword).length > 64)
    ) {
      setMessage("密码须为 6 至 64 个字符，不能全为空白");
      return;
    }
    void run(async () => {
      const r = await commands.remoteSettingsSet(args);
      update(r.status);
      setDraft(
        enabled === false ? { ...draft, enabled: false } : fields(r.status),
      );
      setVersion((v) => v + 1);
      if (!r.status.running) setPin(null);
      else if (r.generatedPin)
        setPin({ value: r.generatedPin, regenerated: false });
      else if (args.newPassword) setPin(null);
      if (!r.status.lastError) setMessage("跨端设置已保存");
      await list();
    });
  }
  function regenerate() {
    void run(async () => {
      const r = await commands.remotePinRegenerate({
        revokeSessions: draft.revokeSessionsOnPasswordChange,
      });
      update(r.status);
      setPin(
        r.status.running && r.generatedPin
          ? { value: r.generatedPin, regenerated: true }
          : null,
      );
      edit({ newPassword: null });
      setVersion((v) => v + 1);
      await list();
    });
  }
  function revoke(sessionId: number | null) {
    void run(async () => {
      await commands.remoteSessionsRevoke({ sessionId });
      await list();
    });
  }
  return (
    <>
      <SettingsRow
        title={
          <span className="remote-heading">
            跨端访问{" "}
            {!quick && (
              <button
                className="icon-action remote-info"
                aria-label={tutorial}
                title={tutorial}
                onClick={() => setGuide(true)}
              >
                <Icon name="info" width={22} height={22} />
              </button>
            )}
          </span>
        }
        description="仅在可信网络中开启。外出访问请使用加密连接。"
      >
        <span className="remote-badge" data-running={status.running}>
          {status.running ? "运行中" : "已停止"}
        </span>
        <SettingsSwitch
          label="启用跨端访问"
          checked={status.enabled}
          disabled={busy}
          onChange={save}
        />
      </SettingsRow>
      {guide && <Guide close={() => setGuide(false)} />}
      {status.lastError && <p role="alert">{status.lastError}</p>}
      {message && <p role="status">{message}</p>}
      {status.running && pin && (
        <SettingsRow
          title={pin.regenerated ? "新访问 PIN" : "首次访问 PIN"}
          description="仅显示一次，请妥善记录。"
        >
          <strong className="remote-pin">{pin.value}</strong>
          <button onClick={() => void copy(pin.value, setMessage)}>
            复制 PIN
          </button>
          <button onClick={() => setPin(null)}>我已记住</button>
        </SettingsRow>
      )}
      {status.running && !covered && <Pair key={version} status={status} />}
      {quick ? (
        status.running && <span>已连接设备 {devices.length} 台</span>
      ) : (
        <>
          <SettingsRow
            title="连接设置"
            description="仅本机模式适用于同机反向代理。"
          >
            <div className="remote-fields">
              <label>
                服务名
                <input
                  disabled={busy}
                  value={draft.serverName}
                  onChange={(e) => edit({ serverName: e.target.value })}
                />
              </label>
              <label>
                监听端口
                <input
                  disabled={busy}
                  type="number"
                  min={1024}
                  max={65535}
                  value={draft.port || ""}
                  onChange={(e) => edit({ port: Number(e.target.value) })}
                />
              </label>
              <label>
                绑定范围
                <select
                  disabled={busy}
                  value={draft.bindMode}
                  onChange={(e) =>
                    edit({
                      bindMode: e.target.value === "lan" ? "lan" : "loopback",
                    })
                  }
                >
                  <option value="lan">局域网</option>
                  <option value="loopback">仅本机</option>
                </select>
              </label>
              <label>
                外部访问地址（Base URL）
                <input
                  disabled={busy}
                  type="url"
                  placeholder="https://…"
                  value={draft.externalUrl ?? ""}
                  onChange={(e) => edit({ externalUrl: e.target.value })}
                />
              </label>
            </div>
          </SettingsRow>
          <SettingsRow
            title="信任反向代理"
            description="只在代理会重写来源 IP 且客户端无法直连时开启，否则限流可能失效。"
          >
            <SettingsSwitch
              label="信任反向代理"
              disabled={busy}
              checked={draft.trustProxy}
              onChange={(trustProxy) => edit({ trustProxy })}
            />
          </SettingsRow>
          <SettingsRow
            title="访问密码 / PIN"
            description={
              status.hasPassword
                ? "已设置。留空保留现有密码。"
                : "首次开启时自动生成 6 位 PIN。"
            }
          >
            <input
              aria-label="新密码"
              type="password"
              autoComplete="new-password"
              placeholder="6–64 个字符"
              disabled={busy}
              value={draft.newPassword ?? ""}
              onChange={(e) => edit({ newPassword: e.target.value || null })}
            />
            <label>
              <input
                type="checkbox"
                disabled={busy}
                checked={draft.revokeSessionsOnPasswordChange}
                onChange={(e) =>
                  edit({ revokeSessionsOnPasswordChange: e.target.checked })
                }
              />
              改密时同时注销全部设备
            </label>
            <button disabled={busy || !status.running} onClick={regenerate}>
              随机刷新 6 位 PIN
            </button>
            <button disabled={busy} onClick={() => save()}>
              保存跨端设置
            </button>
          </SettingsRow>
          <SettingsRow
            title="已连接设备"
            description={
              devices.length ? devices.length + " 台设备" : "暂无已连接设备"
            }
          >
            <button onClick={() => void list()}>刷新设备</button>
            <button
              disabled={busy || !devices.length}
              onClick={() => revoke(null)}
            >
              注销全部设备
            </button>
          </SettingsRow>
          {devices.map((d) => (
            <SettingsRow
              key={d.id}
              title={d.deviceName}
              description={
                "上次活跃 " +
                new Date(d.lastSeenAt).toLocaleString() +
                " · 过期 " +
                new Date(d.expiresAt).toLocaleString()
              }
            >
              <button
                disabled={busy}
                aria-label={"注销 " + d.deviceName}
                onClick={() => revoke(d.id)}
              >
                注销
              </button>
            </SettingsRow>
          ))}
        </>
      )}
    </>
  );
}
export function useRemoteStatus() {
  const resource = useResource(commands.remoteStatus);
  const retryStatus =
    resource.value?.enabled &&
    !resource.value.running &&
    !resource.value.lastError;
  const { reload } = resource;
  useEffect(() => {
    if (!retryStatus) return;
    const timer = setInterval(reload, 1000);
    return () => clearInterval(timer);
  }, [retryStatus, reload]);
  const { update } = resource;
  useEffect(() => {
    function changed(event: Event) {
      update(() => (event as CustomEvent<RemoteServerStatus>).detail);
      // 使尚未返回的旧状态请求失效，也让尚未加载的入口重新读取。
      reload();
    }
    window.addEventListener("remote-status", changed);
    return () => window.removeEventListener("remote-status", changed);
  }, [update, reload]);
  return {
    ...resource,
    publish: (status: RemoteServerStatus) =>
      window.dispatchEvent(
        new CustomEvent("remote-status", { detail: status }),
      ),
  };
}
export function RemoteSettingsGroup() {
  const resource = useRemoteStatus();
  return (
    <SettingsGroup
      id="remote"
      icon="phone"
      title="跨端访问"
      description="手机扫码阅读、远程部署与设备管理"
    >
      {resource.value ? (
        <RemotePanel status={resource.value} update={resource.publish} />
      ) : resource.error ? (
        <button onClick={resource.reload}>重新读取跨端设置</button>
      ) : null}
    </SettingsGroup>
  );
}
