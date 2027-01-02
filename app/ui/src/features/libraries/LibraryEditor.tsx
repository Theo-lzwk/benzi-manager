import { useState } from "react";
import type {
  DesktopLibraries,
  DesktopLibrary,
  LibraryAppearance,
} from "../../ipc";
import { displayName, sameName, iconLabels, presets } from "./catalog";
import { LibraryIcon } from "./CatalogList";

const descriptions = {
  doujin: "最近添加、高评分和探索",
  manga: "继续在读、系列和最近添加",
  ebook: "继续阅读、作者和分类",
};

export function LibraryEditor({
  list,
  item,
  save,
  cancel,
  busy,
}: {
  list: DesktopLibraries;
  item?: DesktopLibrary;
  save: (value: LibraryAppearance, replaceTheme: boolean) => void;
  cancel: () => void;
  busy: boolean;
}) {
  const original = item?.appearance;
  const [name, setName] = useState(original?.displayName ?? "");
  const duplicate = list.libraries.find(
    (other) =>
      other.libraryUid !== item?.libraryUid &&
      sameName(name, other.appearance.displayName),
  );
  const [preset, setPreset] = useState<LibraryAppearance["preset"]>(
    original?.preset ?? "doujin",
  );
  const [icon, setIcon] = useState(original?.icon ?? "book");
  const [theme, setTheme] = useState(original?.theme ?? "");
  const [replaceTheme, setReplaceTheme] = useState(false);
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        if (name.trim() && !busy)
          save(
            { displayName: name.trim(), preset, icon, theme: theme || null },
            replaceTheme,
          );
      }}
    >
      <fieldset className="catalog-editor" disabled={busy}>
        {item && <strong>正在编辑「{displayName(item, list)}」</strong>}
        <label>
          资料库名称
          <input
            autoFocus
            required
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="例如，周末漫画"
          />
        </label>
        {duplicate && (
          <p role="status" className="catalog-error">
            已有同名资料库「{displayName(duplicate, list)}
            」。同名库的数据分开保存，建议换一个容易区分的名称。
          </p>
        )}
        <div className="catalog-types" role="group" aria-label="首页预设">
          {(["doujin", "manga", "ebook"] as const).map((type) => (
            <button
              type="button"
              key={type}
              aria-pressed={type === preset}
              onClick={() => setPreset(type)}
            >
              {presets[type]}
            </button>
          ))}
        </div>
        <p className="muted">
          首页优先显示{descriptions[preset]}
          。更换预设不会重新扫描、修改作品或启用联网。
        </p>
        <div className="catalog-fields">
          <label>
            图标
            <span>
              <LibraryIcon icon={icon} />
              <select value={icon} onChange={(e) => setIcon(e.target.value)}>
                {!Object.hasOwn(iconLabels, icon) && (
                  <option value={icon}>原图标</option>
                )}
                {Object.entries(iconLabels).map(([value, label]) => (
                  <option key={value} value={value}>
                    {label}
                  </option>
                ))}
              </select>
            </span>
          </label>
          <label>
            资料库主题
            <select
              value={theme}
              onChange={(e) => {
                setTheme(e.target.value);
                setReplaceTheme(true);
              }}
            >
              <option value="">跟随全局默认</option>
              <option value="dark">深色</option>
              <option value="light">浅色</option>
            </select>
          </label>
        </div>
        {original ? (
          <label className="catalog-reset">
            <input
              type="checkbox"
              checked={replaceTheme}
              onChange={(e) => setReplaceTheme(e.target.checked)}
              disabled={theme !== (original.theme ?? "")}
            />
            清除此库原有的主题覆盖，应用所选主题
          </label>
        ) : (
          <p className="muted">
            先创建空库，不会开启共享。创建后可以打开新库，添加一个或多个只读根目录。
          </p>
        )}
        <div className="dialog-actions">
          <button type="button" onClick={cancel}>
            取消
          </button>
          <button className="primary" type="submit" disabled={!name.trim()}>
            {original ? "保存更改" : "创建资料库"}
          </button>
        </div>
      </fieldset>
    </form>
  );
}
