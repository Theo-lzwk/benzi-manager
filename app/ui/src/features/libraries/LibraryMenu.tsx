import {
  createContext,
  useContext,
  useEffect,
  useState,
  type ReactNode,
} from "react";
import { Icon } from "../../components/Icon";
import { ToolbarPopover } from "../../components/ToolbarPopover";
import appIcon from "../../assets/app-icon.png";
import type { DesktopLibrary, DesktopLibraries, IpcError } from "../../ipc";
import { desktop } from "../../ipc/desktop";
import { useFeedback } from "../../state/feedback";
import { useResource } from "../../state/useResource";
import { switchWithDeparture } from "../../state/departure";
import { LibraryIcon } from "./CatalogList";
import { displayName, summary, loadCatalog, takeDetachNotice } from "./catalog";
import { LibraryManager, type ManagerTab } from "./LibraryManager";
import { TransferStatus } from "./TransferPanel";
import "./libraries.css";

type LibraryState = {
  list?: DesktopLibraries;
  error?: IpcError;
  reload: () => void;
  manage: (tab: ManagerTab) => void;
};
const LibraryContext = createContext<LibraryState | null>(null);
export function useCurrentLibrary() {
  const list = useContext(LibraryContext)?.list;
  return (
    list?.libraries.find(
      (item) => item.libraryUid === list.context?.libraryUid,
    ) ?? null
  );
}

export function useCurrentLibraryName() {
  const list = useContext(LibraryContext)?.list;
  const current = useCurrentLibrary();
  return current && list ? displayName(current, list) : undefined;
}

export function LibraryProvider({
  children,
  navigate,
  fault,
}: {
  children: ReactNode;
  navigate?: (target: "backup" | "roots") => void;
  fault?: boolean;
}) {
  const catalog = useResource(loadCatalog);
  const [tab, manage] = useState<ManagerTab>();
  const { notify } = useFeedback();
  useEffect(() => {
    const notice = takeDetachNotice();
    if (notice) notify(notice);
  }, [notify]);
  const list = catalog.value?.list;
  const error = catalog.error ?? catalog.value?.error;
  return (
    <LibraryContext.Provider
      value={{ list, error, reload: catalog.reload, manage }}
    >
      {children}
      {list?.revision && !fault && (
        <TransferStatus list={list} onManage={() => manage("transfer")} />
      )}
      {tab && list?.revision && (
        <LibraryManager
          initialTab={tab}
          list={list}
          update={(next) => catalog.update(() => ({ list: next }))}
          reload={catalog.reload}
          close={() => manage(undefined)}
          navigate={navigate}
        />
      )}
    </LibraryContext.Provider>
  );
}

function LibraryRow({
  item,
  menu,
  focus,
  close,
}: {
  item: DesktopLibrary;
  menu?: boolean;
  focus?: boolean;
  close?: () => void;
}) {
  const { report } = useFeedback();
  const current = item.libraryUid === desktop().context?.libraryUid;
  const list = useLibraryCatalog()?.list;
  const name = list ? displayName(item, list) : item.appearance.displayName;
  return (
    <button
      type="button"
      role={menu ? "menuitemradio" : undefined}
      aria-label={name}
      aria-checked={menu ? current : undefined}
      disabled={!!item.unavailable || (!menu && current)}
      data-popover-focus={focus ? "" : undefined}
      className="catalog-choice"
      title={item.unavailable?.message ?? name}
      onClick={() => {
        close?.();
        // 当前项也要参与排序，撤回等待写入的旧选择。空闲同库和已提交阶段由队列判断。
        void switchWithDeparture(item.libraryUid).catch(report);
      }}
    >
      <LibraryIcon icon={item.appearance.icon} />
      <span>{name}</span>
      <small>{summary(item)}</small>
      {current && <Icon name="checkSharp" />}
    </button>
  );
}

export function LibraryMenu({ compact = false }: { compact?: boolean }) {
  const catalog = useContext(LibraryContext);
  const current = useCurrentLibrary();
  if (!catalog) return null;
  const { list, error, manage, reload } = catalog;
  const name = current && list ? displayName(current, list) : "资料库";
  const first = list?.libraries.find((item) => !item.unavailable);
  return (
    <div className={"catalog-menu" + (compact ? " compact" : "")}>
      <ToolbarPopover
        label="切换资料库"
        menu
        fitViewport
        libraryTrigger
        disabled={!!error && !error.retryable}
        onOpen={reload}
        className="catalog-trigger"
        tooltip={"切换资料库 · " + name}
        trigger={
          <>
            <span className="brand-icon">
              <img src={appIcon} alt="" />
            </span>
            <span className="catalog-name">{name}</span>
            <Icon name="chevron" />
          </>
        }
      >
        {(close) => (
          <>
            {list?.libraries.map((item) => (
              <LibraryRow
                key={item.libraryUid}
                item={item}
                menu
                focus={first === item}
                close={close}
              />
            ))}
            {error && (
              <span className="catalog-error" role="alert">
                {error.message}
              </span>
            )}
            {list?.revision ? (
              <div className="catalog-tools">
                <button
                  type="button"
                  role="menuitem"
                  data-popover-focus={!first ? "" : undefined}
                  onClick={() => {
                    close();
                    manage("create");
                  }}
                >
                  <Icon name="plus" />
                  新建资料库
                </button>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => {
                    close();
                    manage("list");
                  }}
                >
                  <Icon name="settings" />
                  管理资料库
                </button>
              </div>
            ) : (
              !list && (
                <button
                  role="menuitem"
                  type="button"
                  data-popover-focus=""
                  onClick={reload}
                >
                  {error ? "重新读取" : "正在读取…"}
                </button>
              )
            )}
          </>
        )}
      </ToolbarPopover>
    </div>
  );
}

export function useLibraryCatalog() {
  return useContext(LibraryContext);
}

export function LibraryChoices() {
  const catalog = useLibraryCatalog();
  const list = catalog?.list;
  if (!list) return null;
  return (
    <>
      {!list.libraries.length && <span>尚未登记资料库。</span>}
      {list.libraries.map((item) => (
        <LibraryRow key={item.libraryUid} item={item} />
      ))}
      {list.revision && (
        <div className="dialog-actions">
          <button
            type="button"
            className="primary"
            onClick={() => catalog.manage("create")}
          >
            <Icon name="plus" />
            新建资料库
          </button>
          <button type="button" onClick={() => catalog.manage("list")}>
            管理资料库
          </button>
          <button type="button" onClick={() => catalog.manage("transfer")}>
            从备份恢复
          </button>
        </div>
      )}
    </>
  );
}
