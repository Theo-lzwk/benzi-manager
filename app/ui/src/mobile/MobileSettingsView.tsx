import { Choice, qualities, layouts, switches, useMobile } from "./shared";
import { isNativeAndroid, openServerManager } from "./native";
export function ReaderOptions({ full = false }: { full?: boolean }) {
  const { settings: s, update } = useMobile();
  return (
    <>
      <Choice
        label="画质"
        options={qualities}
        value={s.quality}
        change={(quality) => update({ quality })}
      />
      <Choice
        label="阅读布局"
        options={layouts}
        value={s.layoutMode}
        change={(layoutMode) => update({ layoutMode })}
      />
      <Choice
        label="阅读方向"
        options={{ rtl: "日漫右开 RTL", ltr: "左开 LTR" }}
        value={s.rtl ? "rtl" : "ltr"}
        change={(d) => update({ rtl: d === "rtl" })}
      />
      {(Object.keys(switches) as (keyof typeof switches)[])
        .filter(
          (k) =>
            k !== "rtl" &&
            (full || (k !== "gloss" && k !== "light" && k !== "hideAds")),
        )
        .map((k) => (
          <label key={k}>
            <input
              type="checkbox"
              checked={s[k]}
              onChange={() => update({ [k]: !s[k] })}
            />
            {switches[k]}
          </label>
        ))}
    </>
  );
}
export function SwitchServer() {
  return isNativeAndroid() ? (
    <button type="button" onClick={openServerManager}>
      切换服务器
    </button>
  ) : null;
}
export function MobileSettingsView({
  name,
  logout,
}: {
  name: string;
  logout: () => void;
}) {
  return (
    <section className="options">
      <h2>阅读与显示</h2>
      <ReaderOptions full />
      <h2>服务器</h2>
      <strong>{name}</strong>
      {location.origin}
      <SwitchServer />
      <button onClick={logout}>退出登录</button>
    </section>
  );
}
