import { createContext, useContext } from "react";
import type { LibraryOption, LibrarySelection } from "./api";
import { Glyph, IconButton } from "./Icon";
import { useModalDialog } from "./shared";

const icons = {
  book: "书架",
  series: "归入系列",
  article: "详情",
  image: "更换封面",
  star: "星标",
  heart: "评分",
  folder: "文件夹",
} as const;

function LibraryGlyph({ icon }: { icon: string }) {
  return (
    <Glyph
      icon={
        Object.hasOwn(icons, icon) ? icons[icon as keyof typeof icons] : "书架"
      }
    />
  );
}

export const LibraryMenu = createContext<{
  current?: LibraryOption;
  open: boolean;
  show: () => void;
  logout: () => void;
  switchServer: (run: () => void) => void;
} | null>(null);

// 详情或阅读重挂失败时，允许在不离开现场的情况下处理旧库草稿和进度。
export function LibraryRecovery() {
  const menu = useContext(LibraryMenu);
  if (!menu?.current) return null;
  return (
    <div className="libraryRecovery">
      <LibraryTrigger />
      <button type="button" onClick={menu.logout}>
        退出登录
      </button>
    </div>
  );
}

export function LibraryTrigger({ fallback = "" }: { fallback?: string }) {
  const menu = useContext(LibraryMenu);
  if (!menu?.current) return fallback || null;
  const item = menu.current;
  return (
    <button
      type="button"
      data-library-trigger=""
      className="libraryTrigger"
      aria-haspopup="dialog"
      aria-expanded={menu.open}
      aria-label={
        "切换资料库，当前为" + item.name + (item.unavailable ? "，离线" : "")
      }
      onClick={menu.show}
    >
      <LibraryGlyph icon={item.icon} />
      <span>{item.name}</span>
      {item.unavailable && <Glyph icon="离线" />}
      <Glyph icon="展开" />
    </button>
  );
}

export function MobileLibraries({
  selection,
  close,
  choose,
  retry,
  logout,
  pending,
  error,
}: {
  selection?: LibrarySelection;
  close?: () => void;
  choose: (item: LibraryOption) => void;
  retry: () => void;
  logout: () => void;
  pending: boolean;
  error: string;
}) {
  const ref = useModalDialog(!!close);
  const title = close ? "切换资料库" : "选择资料库";
  const content = (
    <section className="libraryChoices">
      <header>
        <h2>{title}</h2>
        {close && (
          <IconButton icon="关闭" label="关闭资料库菜单" onClick={close} />
        )}
      </header>
      {selection?.libraries.map((item) => {
        const active = item.libraryUid === selection.libraryUid;
        return (
          <button
            type="button"
            className="libraryRow"
            key={item.libraryUid}
            aria-current={active ? "true" : undefined}
            disabled={pending || item.unavailable}
            onClick={() => choose(item)}
          >
            <LibraryGlyph icon={item.icon} />
            <span>
              <strong>{item.name}</strong>
              <small>
                {item.workCount} 本 · {item.unavailable ? "离线" : "在线"} ·{" "}
                {item.role === "reader" ? "只读访客" : "管理员"}
              </small>
            </span>
            {active && <Glyph icon="勾选" />}
          </button>
        );
      })}
      {pending ? (
        <p role="status">正在连接资料库…</p>
      ) : !selection?.libraries.length && !error ? (
        <p>暂无可用资料库，请联系电脑端管理员开放访问后重试。</p>
      ) : !close && selection?.libraries.every((item) => item.unavailable) ? (
        <p>资料库均已离线，请联系电脑端管理员检查后重试。</p>
      ) : null}
      {error && <p role="alert">{error}</p>}
      {!close && (
        <footer>
          <button disabled={pending} onClick={retry}>
            重试
          </button>
          <button onClick={logout}>退出登录</button>
        </footer>
      )}
    </section>
  );
  return close ? (
    <dialog
      ref={ref}
      className="libraryDialog"
      aria-label={title}
      onCancel={(e) => {
        e.preventDefault();
        close();
      }}
      onClick={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      {content}
    </dialog>
  ) : (
    <main className="libraryLanding">{content}</main>
  );
}
