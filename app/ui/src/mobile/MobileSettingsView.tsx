import { useState, useEffect } from "react";
import {
  qualities,
  layouts,
  switches,
  useMobile,
  useBackLayer,
  themes,
} from "./shared";
import { isNativeAndroid, openServerManager } from "./native";
import { IconButton } from "./Icon";
const directions = { rtl: "从右到左（日漫）", ltr: "从左到右" };
const labels = {
  ...switches,
  background: "阅读背景",
  rtl: "阅读方向",
  layoutMode: "阅读布局",
  quality: "画质",
  theme: "主题",
};
const hints = {
  background: "切换画布底色",
  rtl: "选择翻页和跨页排列方向",
  fillHeight: "适应屏幕或按画面高度缩放",
  coverAlone: "将第一页作为独立封面",
  hideAds: "阅读时自动跳过广告页",
  keep: "阅读期间保持屏幕常亮",
  volume: "用音量键上下翻页",
  gloss: "标题显示本地片假名注音",
  layoutMode: "自动模式按折叠状态和屏幕比例切换单双页",
  quality: "原图保留细节，WebP 节省流量",
  theme: "跟随系统可自动切换浅色与深色",
};
const choices = {
  background: { white: "白底", black: "黑底" },
  rtl: directions,
  layoutMode: layouts,
  quality: qualities,
  theme: themes,
};
type Key = keyof typeof labels;
const groups: { section: string; name: string; keys: Key[] }[] = [
  { section: "显示与外观", name: "外观与主题", keys: ["theme", "gloss"] },
  {
    section: "阅读设置",
    name: "阅读习惯",
    keys: ["background", "rtl", "hideAds", "keep", "volume"],
  },
  {
    section: "阅读设置",
    name: "折叠屏与大屏",
    keys: ["layoutMode", "coverAlone", "fillHeight"],
  },
  { section: "阅读设置", name: "画质与传输", keys: ["quality"] },
  { section: "系统与连接", name: "服务器与账号", keys: [] },
];
export function ReaderOptions({
  items = ["keep", "volume"],
}: {
  items?: Key[];
}) {
  const { settings: s, update } = useMobile();
  return (
    <>
      {items.map((k) => {
        const text = (
          <span>
            {labels[k]}
            <small>{hints[k]}</small>
          </span>
        );
        if (k === "fillHeight")
          return (
            <div className="setting" key={k}>
              缩放模式
              <div className="segments">
                {["适应屏幕", "填满高度"].map((title, i) => (
                  <button
                    key={title}
                    aria-pressed={s.fillHeight === !!i}
                    onClick={() => update({ fillHeight: !!i })}
                  >
                    {title}
                  </button>
                ))}
              </div>
            </div>
          );
        if (
          k === "rtl" ||
          k === "layoutMode" ||
          k === "quality" ||
          k === "background" ||
          k === "theme"
        ) {
          const value = k === "rtl" ? (s.rtl ? "rtl" : "ltr") : s[k];
          return (
            <div className="setting" key={k}>
              {text}
              <div className="segments" role="group" aria-label={labels[k]}>
                {Object.entries(choices[k]).map(([id, title]) => (
                  <button
                    key={id}
                    aria-pressed={value === id}
                    onClick={() =>
                      update(k === "rtl" ? { rtl: id === "rtl" } : { [k]: id })
                    }
                  >
                    {title}
                  </button>
                ))}
              </div>
            </div>
          );
        }
        return (
          <label className="setting" key={k}>
            {text}
            <input
              type="checkbox"
              checked={s[k]}
              onChange={() => update({ [k]: !s[k] })}
            />
          </label>
        );
      })}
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
  close: finish,
  version,
}: {
  name: string;
  logout?: () => void;
  close: () => void;
  version: string;
}) {
  const [closing, leave] = useState(false);
  function close() {
    leave(true);
  }
  useEffect(() => {
    if (closing) {
      const timer = window.setTimeout(finish, 220);
      return () => window.clearTimeout(timer);
    }
  }, [closing, finish]);
  const [query, search] = useState("");
  const [selected, choose] = useState("");
  useEffect(() => {
    function escape(e: KeyboardEvent) {
      if (e.key === "Escape") leave(true);
    }
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, []);
  const [wide, setWide] = useState(window.innerWidth >= 600);
  useEffect(() => {
    const resize = () => setWide(window.innerWidth >= 600);
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, []);
  useBackLayer("settings", selected && !wide ? () => choose("") : close);
  const q = query.trim().toLowerCase();
  const matches = groups.flatMap((g) => {
    const summary =
      g.keys.map((k) => labels[k]).join(" · ") ||
      name + " · 切换服务器" + (logout ? " · 退出登录" : "");
    const all = [g.name, g.section, ...(g.keys.length ? [] : [summary])]
      .join("")
      .toLowerCase()
      .includes(q);
    const keys = all
      ? g.keys
      : g.keys.filter((k) =>
          (
            labels[k] +
            hints[k] +
            Object.values(choices[k as keyof typeof choices] ?? {}).join("")
          )
            .toLowerCase()
            .includes(q),
        );
    return all || keys.length ? [{ ...g, summary, keys }] : [];
  });
  const active = matches.find((g) => g.name === selected) ?? matches[0];
  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="设置"
      className="shade scrim"
      data-closing={closing}

      onClick={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <div className="sheet" data-detail={!!selected}>
        <div className="categories">
          <div className="line">
            <IconButton icon="关闭" label="关闭设置" onClick={close} />
            <input
              type="search"
              aria-label="搜索设置"
              placeholder="搜索设置"
              value={query}
              onChange={(e) => {
                search(e.target.value);
                choose("");
              }}
            />
          </div>
          <div className="groups">
            {matches.map((g, i) => (
              <div key={g.name}>
                {matches[i - 1]?.section !== g.section && <h3>{g.section}</h3>}
                <button
                  aria-current={wide && active === g ? "true" : undefined}
                  onClick={() => choose(g.name)}
                >
                  {g.name}
                  <small>{g.summary}</small>
                </button>
              </div>
            ))}
            {!active && <p>没有匹配的设置</p>}
          </div>
          <small>{version}</small>
        </div>
        {active && (
          <section key={active.name + q} className="settingsBody">
            <div className="line">
              <IconButton
                icon="返回"
                label="返回设置分类"
                onClick={() => choose("")}
              />
              <h2>{active.name}</h2>
            </div>
            {active.keys.length ? (
              <ReaderOptions items={active.keys} />
            ) : (
              <div className="options">
                <strong>{name}</strong>
                {location.origin}
                <SwitchServer />
                {logout && <button onClick={logout}>退出登录</button>}
              </div>
            )}
          </section>
        )}
      </div>
    </div>
  );
}
