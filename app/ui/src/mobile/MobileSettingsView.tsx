import { LibraryMenu } from "./MobileLibraries";
import { accentLabels } from "../theme/accent";
import appIcon from "../assets/app-icon.png";
import { version as webVersion } from "../../package.json";
import { PageHeader } from "./MobileParts";
import { SearchField } from "./shared";
import { usePageValue } from "./navigation";
import { useState, useEffect, useContext } from "react";
import {
  qualities,
  layouts,
  switches,
  useMobile,
  useBackLayer,
  themes,
  surfaces,
} from "./shared";
import {
  appVersion,
  openRelease,
  isNativeAndroid,
  openServerManager,
} from "./native";
import { IconButton } from "./Icon";
const directions = { rtl: "从右到左（日漫）", ltr: "从左到右" };
const labels = {
  ...switches,
  background: "阅读背景",
  rtl: "阅读方向",
  layoutMode: "阅读布局",
  quality: "画质",
  theme: "主题",
  accent: "主题色",
  surface: "背景风格",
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
  accent: "用于按钮、图标和选中项，默认为活力黄",
  surface: "纯色简洁清晰，柔光渐变增添柔和层次",
};
const choices = {
  background: { white: "白底", black: "黑底" },
  rtl: directions,
  layoutMode: layouts,
  quality: qualities,
  theme: themes,
  accent: accentLabels,
  surface: surfaces,
};
const compactChoices = {
  ...choices,
  layoutMode: { ...layouts, auto: "自动", strip: "条漫" },
  quality: {
    original: "原图",
    high: "高清",
    medium: "均衡",
    data_saver: "省流",
  },
  rtl: { ...directions, rtl: "从右到左" },
};
type Key = keyof typeof labels;
const groups: { section: string; name: string; keys: Key[] }[] = [
  {
    section: "显示与外观",
    name: "外观与主题",
    keys: ["theme", "accent", "surface", "gloss"],
  },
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
  { section: "系统与连接", name: "版本与更新", keys: [] },
  { section: "系统与连接", name: "服务器与账号", keys: [] },
];
export function ReaderOptions({
  compact = false,
  items = ["keep", "volume"],
}: {
  compact?: boolean;
  items?: Key[];
}) {
  const { settings: s, update } = useMobile();
  return (
    <>
      {items.map((k) => {
        const text = (
          <span>
            {labels[k]}
            {!compact && <small>{hints[k]}</small>}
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
          k === "theme" ||
          k === "accent" ||
          k === "surface"
        ) {
          const value = k === "rtl" ? (s.rtl ? "rtl" : "ltr") : s[k];
          return (
            <div className="setting" key={k}>
              {text}
              <div
                className="segments"
                data-pref={k}
                role="group"
                aria-label={labels[k]}
              >
                {Object.entries((compact ? compactChoices : choices)[k]).map(
                  ([id, title]) => (
                    <button
                      key={id}
                      aria-pressed={value === id}
                      onClick={() =>
                        update(
                          k === "rtl" ? { rtl: id === "rtl" } : { [k]: id },
                        )
                      }
                    >
                      {k === "accent" && (
                        <span
                          aria-hidden="true"
                          className="accent-swatch"
                          style={{ backgroundColor: id }}
                        />
                      )}
                      {title}
                    </button>
                  ),
                )}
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
  const menu = useContext(LibraryMenu);
  return isNativeAndroid() ? (
    <button
      type="button"
      onClick={() =>
        menu ? menu.switchServer(openServerManager) : openServerManager()
      }
    >
      切换服务器
    </button>
  ) : null;
}
export function MobileSettingsView({
  name,
  logout,
  close: finish,
  serverVersion,
}: {
  name: string;
  logout?: () => void;
  close: () => void;
  serverVersion: string;
}) {
  const { api } = useMobile();
  const signedIn = !!logout;
  const [result, setResult] =
    useState<Awaited<ReturnType<typeof api.checkUpdate>>>();
  const [failed, fail] = useState(false);
  const [downloadFailed, failDownload] = useState(false);
  const [attempt, retry] = useState(0);
  useEffect(() => {
    if (!signedIn) return;
    const controller = new AbortController();
    api.checkUpdate(controller.signal).then(
      (data) => {
        if (!controller.signal.aborted) setResult(data);
      },
      () => {
        if (!controller.signal.aborted) fail(true);
      },
    );
    return () => controller.abort();
  }, [api, attempt, signedIn]);
  const current = appVersion();
  const server = result?.serverVersion || serverVersion;
  const download = result?.apkUrl || result?.releaseUrl;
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
  const [query, search] = usePageValue<"settingsQuery", string>(
    "settingsQuery",
    "",
  );
  const [selected, choose] = usePageValue<"category", string>("category", "");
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
      g.name === "版本与更新"
        ? result?.hasUpdate
          ? "发现新版本 " + result.latestVersion
          : "检查 GitHub 更新"
        : g.keys.map((k) => labels[k]).join(" · ") ||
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
      <div className="sheet settingsPage" data-detail={!!selected}>
        <div className="categories">
          <PageHeader
            className="settingsHeader"
            label="关闭设置"
            onClick={wide ? undefined : close}
          >
            {wide && (
              <IconButton icon="关闭" label="关闭设置" onClick={close} />
            )}
            <h2>设置</h2>
          </PageHeader>
          <div className="settingsSearchRow">
            <SearchField
              label="搜索设置"
              value={query}
              change={(value) => {
                search(value);
                choose("");
              }}
            />
          </div>
          <div className="groups">
            {matches.map((g, i) => (
              <div
                className={
                  i > 0 && matches[i - 1]?.section !== g.section
                    ? "groupSectionStart"
                    : undefined
                }
                key={g.name}
              >
                {matches[i - 1]?.section !== g.section && <h3>{g.section}</h3>}
                <button
                  aria-current={wide && active === g ? "true" : undefined}
                  onClick={() => choose(g.name)}
                >
                  <span className="groupItemTitle">{g.name}</span>
                  <small>{g.summary}</small>
                </button>
              </div>
            ))}
            {!active && <p className="muted">没有匹配的设置</p>}
          </div>
        </div>
        {active && (
          <section key={active.name + q} className="settingsBody">
            <PageHeader
              className="settingsHeader"
              label="返回设置分类"
              onClick={wide ? undefined : () => choose("")}
            >
              <h2>{active.name}</h2>
            </PageHeader>
            <div className="settingsBodyContent">
              {active.name === "版本与更新" ? (
                <div className="about">
                  <section className="aboutBrand">
                    <img src={appIcon} alt="" width="80" height="80" />
                    <div>
                      <h3>本子管理器</h3>
                      <span>
                        {current
                          ? "手机 App " + current
                          : "移动网页版 " + webVersion}
                      </span>
                      {server && <small>服务端 {server}</small>}
                    </div>
                  </section>
                  <section>
                    <h3>检查更新</h3>
                    <div role="status">
                      {!logout ? (
                        "登录后检查更新"
                      ) : failed ? (
                        "检查更新失败"
                      ) : !result ? (
                        "正在检查更新…"
                      ) : result.hasUpdate ? (
                        <strong>最新版本 {result.latestVersion}</strong>
                      ) : (
                        "已是最新版本"
                      )}
                    </div>
                    {logout && (
                      <button
                        disabled={!result && !failed}
                        onClick={() => {
                          fail(false);
                          failDownload(false);
                          setResult(undefined);
                          retry((n) => n + 1);
                        }}
                      >
                        重新检查
                      </button>
                    )}
                  </section>
                  <section>
                    <h3>版本说明与下载</h3>
                    <p className="releaseNotes">
                      {result?.notes || "暂无版本说明"}
                    </p>
                    {result?.releaseUrl && (
                      <button
                        onClick={() =>
                          failDownload(!openRelease(result.releaseUrl))
                        }
                      >
                        查看发布说明
                      </button>
                    )}
                    {result?.hasUpdate && download && (
                      <button
                        className="primary"
                        onClick={() => failDownload(!openRelease(download))}
                      >
                        下载更新
                      </button>
                    )}
                    {downloadFailed && (
                      <p role="alert">
                        无法打开下载链接，请检查 App 版本或更新地址
                      </p>
                    )}
                  </section>
                  <section>
                    <h3>问题反馈</h3>
                    <small>暂未配置反馈渠道</small>
                  </section>
                </div>
              ) : active.keys.length ? (
                <ReaderOptions items={active.keys} />
              ) : (
                <div className="options">
                  <strong>{name}</strong>
                  {location.origin}
                  <SwitchServer />
                  {logout && <button onClick={logout}>退出登录</button>}
                </div>
              )}
            </div>
          </section>
        )}
      </div>
    </div>
  );
}
