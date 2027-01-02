import { useLayoutEffect, useRef, useState } from "react";
import { Modal, ConfirmDialog } from "../../components/Feedback";
import { Icon } from "../../components/Icon";
import {
  commands,
  toIpcError,
  type DesktopLibraries,
  type DesktopLibrary,
  type LibraryDetachPreview,
  type LibraryEdit,
} from "../../ipc";
import { documentClosed } from "../../ipc/desktop";
import { useFeedback } from "../../state/feedback";
import { switchWithDeparture, withDeparture } from "../../state/departure";
import { uiPrefix } from "../../state/preferenceKeys";
import { clearUiOverride, setRegisteredTheme } from "../../state/uiPrefs";
import { displayName, detach, openRoots, verifyCatalog } from "./catalog";
import { CatalogList } from "./CatalogList";
import { LibraryEditor } from "./LibraryEditor";
import { TransferPanel } from "./TransferPanel";

export type ManagerTab = "list" | "create" | "transfer";
type View = ManagerTab | { edit: DesktopLibrary } | { created: DesktopLibrary };

export function LibraryManager({
  initialTab,
  list,
  update,
  close,
  navigate,
  reload,
}: {
  initialTab: ManagerTab;
  list: DesktopLibraries;
  update: (next: DesktopLibraries) => void;
  close: () => void;
  reload: () => void;
  navigate?: (target: "roots" | "backup") => void;
}) {
  const { notify, report } = useFeedback();
  const [view, setView] = useState<View>(initialTab);
  const [preview, setPreview] = useState<LibraryDetachPreview>();
  const active = useRef(false);
  const opener = useRef<HTMLElement | null>(null);
  const [busy, setBusy] = useState(false);
  useLayoutEffect(() => {
    if (busy) return;
    // 管理页的 fieldset 会先于切换队列禁用，等它恢复后才能把焦点还给原按钮。
    if (!documentClosed.aborted && opener.current?.isConnected)
      opener.current.focus({ preventScroll: true });
    opener.current = null;
  }, [busy]);
  const current = list.libraries.find(
    (item) => item.libraryUid === list.context?.libraryUid,
  );
  const editing =
    typeof view === "object" && "edit" in view ? view.edit : undefined;
  const created =
    typeof view === "object" && "created" in view ? view.created : undefined;
  function run(action: () => Promise<unknown>) {
    if (active.current || busy) return;
    active.current = true;
    setBusy(true);
    void action()
      .catch((error) => {
        if (documentClosed.aborted) return;
        report(error);
        if (toIpcError(error).code === "conflict") {
          setView("list");
          reload();
        }
      })
      .finally(() => {
        active.current = false;
        setBusy(false);
      });
  }

  function openLibrary(uid: string, addRoots = false) {
    if (document.activeElement instanceof HTMLButtonElement)
      opener.current = document.activeElement;
    run(() => (addRoots ? openRoots(uid) : switchWithDeparture(uid)));
  }

  async function manage(operation: LibraryEdit) {
    const next = verifyCatalog(
      await commands.librariesManage({ revision: list.revision, operation }),
    );
    update(next);
    return next;
  }
  function save(
    appearance: DesktopLibrary["appearance"],
    replaceTheme: boolean,
  ) {
    run(async () => {
      if (editing) {
        const libraryUid = editing.libraryUid;
        await manage({ update: { libraryUid, appearance } });
        setView("list");
        if (replaceTheme) {
          try {
            if (current?.libraryUid === libraryUid && navigate) {
              setRegisteredTheme(appearance.theme);
              clearUiOverride("theme");
            } else
              localStorage.removeItem(
                uiPrefix + "library." + libraryUid + ".theme",
              );
          } catch {
            notify(
              "资料库已更新，但无法清除原主题覆盖，请检查本机存储后重试。",
            );
          }
        }
      } else {
        const next = await manage({ create: appearance });
        const added = next.libraries.filter(
          (entry) =>
            !list.libraries.some((old) => old.libraryUid === entry.libraryUid),
        );
        if (added.length === 1) setView({ created: added[0] });
        else {
          setView("list");
          notify("已提交创建，请在列表中核对新库。");
        }
      }
    });
  }
  function go(target: "roots" | "backup") {
    run(async () => {
      if (navigate && (await withDeparture(async () => {}))) {
        close();
        navigate(target);
      }
    });
  }
  function remove(item: DesktopLibrary) {
    run(async () => {
      // 解除期间若监控仍在交回句柄，下一次预览之前尝试完成该库的释放。
      if (
        item.unavailable?.code === "busy" &&
        item.libraryUid !== list.context?.libraryUid
      ) {
        await commands.libraryRelease({ libraryUid: item.libraryUid });
        reload();
      }
      const result = await commands.libraryDetachPreview({
        libraryUid: item.libraryUid,
        revision: list.revision,
      });
      if (
        result.libraryUid !== item.libraryUid ||
        result.revision !== list.revision
      ) {
        reload();
        notify("资料库已变化，请重新预览。");
        return;
      }
      setPreview({ ...result, displayName: displayName(item, list) });
    });
  }
  function answer(target: LibraryDetachPreview, confirmed: boolean) {
    run(async () => {
      setPreview(undefined);
      if (!confirmed) {
        await detach(target, false);
        return;
      }
      const perform = async () => {
        const message = await detach(target, true);
        if (!documentClosed.aborted) {
          if (message) notify(message);
          reload();
        }
      };
      try {
        if (target.current) {
          if (!(await withDeparture(perform))) await detach(target, false);
        } else await perform();
      } catch (error) {
        if (!documentClosed.aborted) reload();
        throw error;
      }
    });
  }
  const title =
    view === "create"
      ? "新建资料库"
      : editing
        ? "编辑资料库"
        : created
          ? "资料库已创建"
          : "管理资料库";
  const main = view === "list" || view === "transfer";
  function leave() {
    if (!busy && !active.current) {
      if (!main && initialTab !== "create") setView("list");
      else close();
    }
  }
  return (
    <Modal
      title={title}
      className="catalog-dialog"
      onClose={leave}
      closeOnBackdrop={false}
    >
      <div className="catalog-head">
        <h2>{title}</h2>
        <button
          className="icon-button"
          type="button"
          aria-label="关闭资料库管理"
          onClick={leave}
          disabled={busy}
        >
          <Icon name="close" />
        </button>
      </div>
      {main && (
        <div className="catalog-tabs">
          <button
            type="button"
            aria-pressed={view === "list"}
            disabled={busy}
            onClick={() => setView("list")}
          >
            资料库列表
          </button>
          <button
            type="button"
            aria-pressed={view === "transfer"}
            disabled={busy}
            onClick={() => setView("transfer")}
          >
            拆分与恢复
          </button>
        </div>
      )}
      <div className="catalog-body" key={title + String(view)}>
        {view === "list" && (
          <CatalogList
            list={list}
            busy={busy}
            edit={(item) => setView(item ? { edit: item } : "create")}
            remove={remove}
            manage={(op) => run(() => manage(op))}
            roots={navigate ? () => go("roots") : undefined}
            open={openLibrary}
          />
        )}
        {view === "transfer" && (
          <TransferPanel
            currentName={
              navigate && current ? displayName(current, list) : null
            }
            onBusyChange={setBusy}
            onBackupSettings={navigate ? () => go("backup") : undefined}
            onManageRoots={navigate ? () => go("roots") : undefined}
            onCancel={() => setView("list")}
          />
        )}
        {(view === "create" || editing) && (
          <LibraryEditor
            list={list}
            item={editing}
            save={save}
            cancel={leave}
            busy={busy}
          />
        )}
        {created && (
          <>
            <p>
              「{displayName(created, list)}
              」已创建。添加的根目录只属于这个新库。也可以稍后从管理页继续。
            </p>
            <div className="dialog-actions">
              <button type="button" onClick={close} disabled={busy}>
                稍后添加
              </button>
              <button
                type="button"
                className="primary"
                disabled={busy}
                onClick={() => openLibrary(created.libraryUid, true)}
              >
                打开并添加根目录
              </button>
            </div>
          </>
        )}
      </div>
      {preview && (
        <ConfirmDialog
          title="从列表移除"
          action="确认移除"
          busy={busy}
          onCancel={() => answer(preview, false)}
          onConfirm={() => answer(preview, true)}
          message={
            <>
              <p>
                将「{preview.displayName}
                」从列表移除？原文件、索引、备份和根目录归属都会保留。
              </p>
              <p>
                受影响的任务 {preview.activeJobs} 个，设备会话{" "}
                {preview.remoteSessions} 个。移除后相关设备将失去访问权限。
              </p>
              {(preview.current || preview.lastLibrary) && (
                <p>
                  {preview.lastLibrary ? "这是最后一个资料库。" : ""}
                  移除后将返回选择页。
                </p>
              )}
            </>
          }
        />
      )}
    </Modal>
  );
}
