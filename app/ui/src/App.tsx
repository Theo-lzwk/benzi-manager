import { useEffect, useState } from "react";
import { commands, type AppInfo } from "./ipc";
import "./theme/tokens.css";
import "./App.css";

export function App() {
  const [info, setInfo] = useState<AppInfo>();
  const [loadFailed, setLoadFailed] = useState(false);
  const [theme, setTheme] = useState<"dark" | "light">("dark");

  useEffect(() => {
    let active = true;
    void commands.appInfo().then(
      (result) => {
        if (active) setInfo(result);
      },
      () => {
        if (active) setLoadFailed(true);
      },
    );
    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
  }, [theme]);

  return (
    <>
      <header className="top-bar">
        <h1>
          本子管理器 <span>v{info?.version ?? __APP_VERSION__}</span>
        </h1>
        <button
          type="button"
          onClick={() => setTheme(theme === "dark" ? "light" : "dark")}
        >
          {theme === "dark" ? "切换到浅色" : "切换到深色"}
        </button>
      </header>
      <main>
        {info ? (
          <dl className="directories">
            <dt>数据目录</dt>
            <dd className="path">{info.dataDir}</dd>
            <dt>资料库</dt>
            <dd>
              <span className={info.libraryReadable ? "readable" : "status"}>
                {info.libraryReadable
                  ? "✔ 可读"
                  : info.library === null
                    ? "未配置"
                    : "无法读取"}
              </span>
              {info.library && <div className="path">{info.library}</div>}
            </dd>
          </dl>
        ) : (
          <p role="status">
            {loadFailed ? "无法读取应用信息。" : "正在读取应用信息…"}
          </p>
        )}
      </main>
    </>
  );
}
