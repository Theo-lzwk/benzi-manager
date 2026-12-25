import { useMobile, themes } from "./shared";
import { isNativeAndroid, scanQr } from "./native";
import { SwitchServer } from "./MobileSettingsView";
import { Glyph } from "./Icon";
export function MineView({
  name,
  status,
  history,
  settings,
  logout,
}: {
  name: string;
  status: "连接" | "离线" | "异常";
  history: () => void;
  settings: () => void;
  logout: () => void;
}) {
  const { identity, settings: preferences, update } = useMobile();
  return (
    <section className="mine options">
      <article>
        <div className="line">
          <strong>{name || location.host}</strong>
          <span data-state={status}>
            <Glyph icon={status} />
            {status === "连接" ? "在线" : status}
          </span>
        </div>
        <small>{identity?.role === "reader" ? "只读访客" : "管理员"}</small>
        {isNativeAndroid() && (
          <div className="line">
            <button onClick={scanQr}>
              <Glyph icon="扫码" />
              扫码配对
            </button>
            <SwitchServer />
          </div>
        )}
      </article>
      <button onClick={history}>
        <Glyph icon="历史" /> 阅读历史
      </button>
      <button onClick={settings}>
        <Glyph icon="设置" /> 应用与阅读设置
      </button>
      <div className="segments">
        {(Object.keys(themes) as (keyof typeof themes)[]).map((theme) => (
          <button
            key={theme}
            aria-pressed={preferences.theme === theme}
            onClick={() => update({ theme })}
          >
            {themes[theme]}
          </button>
        ))}
      </div>
      <button onClick={logout}>退出登录</button>
    </section>
  );
}
