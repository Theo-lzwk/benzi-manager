import type { DesktopLibrary, DesktopLibraries, LibraryEdit } from "../../ipc";
import { Icon } from "../../components/Icon";
import { displayName, iconLabels, presets, summary } from "./catalog";

export function LibraryIcon({ icon }: { icon: string }) {
  return (
    <Icon
      name={
        icon === "book" || !Object.hasOwn(iconLabels, icon)
          ? "library"
          : (icon as Exclude<keyof typeof iconLabels, "book">)
      }
    />
  );
}

export function CatalogList({
  list,
  busy,
  edit,
  remove,
  manage,
  roots,
  open,
}: {
  list: DesktopLibraries;
  busy: boolean;
  edit: (item?: DesktopLibrary) => void;
  remove: (item: DesktopLibrary) => void;
  manage: (op: LibraryEdit) => void;
  roots?: () => void;
  open: (uid: string) => void;
}) {
  function reorder(index: number, step: number) {
    const order = list.libraries.map((item) => item.libraryUid);
    const [target] = order.splice(index, 1);
    order.splice(index + step, 0, target);
    manage({ reorder: order });
  }
  return (
    <fieldset className="catalog-list" disabled={busy}>
      <div className="catalog-options">
        <label>
          启动时打开
          <select
            aria-label="启动时打开"
            value={
              typeof list.startup === "string"
                ? list.startup
                : list.startup.fixed
            }
            onChange={(event) => {
              const value = event.target.value;
              manage({
                startup:
                  value === "choose" || value === "last"
                    ? value
                    : { fixed: value },
              });
            }}
          >
            <option value="last">上次使用</option>
            <option value="choose">每次询问</option>
            {list.libraries.map((item) => (
              <option
                key={item.libraryUid}
                value={item.libraryUid}
                disabled={!!item.unavailable}
              >
                固定 · {displayName(item, list)}
              </option>
            ))}
          </select>
        </label>
        <button type="button" className="primary" onClick={() => edit()}>
          <Icon name="plus" />
          新建资料库
        </button>
      </div>
      {!list.libraries.length && (
        <p className="muted">
          尚未登记资料库。可以新建空库，或从备份另存新库。
        </p>
      )}
      {list.libraries.map((item, index) => {
        const {
          libraryUid,
          appearance: { icon, preset },
          unavailable,
        } = item;
        const name = displayName(item, list);
        const current = libraryUid === list.context?.libraryUid;
        return (
          <div className="catalog-entry" key={libraryUid}>
            <span className="catalog-symbol">
              <LibraryIcon icon={icon} />
            </span>
            <div className="catalog-info">
              <strong title={name}>{name}</strong>
              <small>
                {current ? "当前 · " : ""}
                {presets[preset]} · {summary(item)}
              </small>
              {unavailable && <p role="status">{unavailable.message}</p>}
            </div>
            <div className="catalog-actions">
              {current && roots ? (
                <button type="button" onClick={roots}>
                  管理根目录
                </button>
              ) : (
                !current && (
                  <button
                    type="button"
                    disabled={!!unavailable}
                    onClick={() => open(libraryUid)}
                  >
                    打开
                  </button>
                )
              )}
              <button
                type="button"
                onClick={() => edit(item)}
                aria-label={"编辑 " + name}
              >
                编辑
              </button>
              <button
                type="button"
                className="icon-button"
                title="上移"
                aria-label={"上移 " + name}
                disabled={index === 0}
                onClick={() => reorder(index, -1)}
              >
                <Icon name="arrowUp" />
              </button>
              <button
                type="button"
                className="icon-button"
                title="下移"
                aria-label={"下移 " + name}
                disabled={index === list.libraries.length - 1}
                onClick={() => reorder(index, 1)}
              >
                <Icon name="arrowDown" />
              </button>
              <button
                type="button"
                aria-label={"从列表移除 " + name}
                onClick={() => remove(item)}
              >
                从列表移除
              </button>
            </div>
          </div>
        );
      })}
      <p className="muted">
        根目录、作品和阅读记录按库分开。需要调整目录时，请先打开对应资料库。
      </p>
    </fieldset>
  );
}
