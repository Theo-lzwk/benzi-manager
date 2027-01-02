import { useLayoutEffect } from "react";
import { Icon } from "../../components/Icon";
import { usePageState } from "../../state/pageMemory";
import type { ReadingSettings, ReadingMode, TagNamespace } from "../../ipc";
import {
  ReadingControls,
  useReadingSettings,
  type Controls,
} from "./ReadingBlockActions";
import { categories } from "./ImportRules";
import { ReadingPreferences } from "./ReadingPreferences";
import { useTagInputGuard } from "./useTagInputGuard";
import "./readingManagement.css";

type Props = {
  revision: number;
  openRules: () => void;
  openDictionary: (section: "名称对照表" | "屏蔽管理") => void;
  changed: () => void;
};

const modes = {
  manual: ["手动", "自己选标签，不提示常用。"],
  learning: ["学习", "在多部作品中添加后，提示设为常用。"],
  curated: ["常用优先", "陌生标签默认收起，不提示常用。"],
} as const;

function scope(
  settings: ReadingSettings,
  mode: ReadingMode,
  selected: TagNamespace[],
) {
  return categories.filter(
    ([key]) =>
      mode !== "manual" &&
      settings.rules?.[key] === "auto" &&
      selected.includes(key),
  );
}

function description(
  settings: ReadingSettings,
  mode: ReadingMode,
  selected: TagNamespace[],
) {
  if (!settings.rules) return "本地元数据已关闭，不检查作品自带标签。";
  const enabled = scope(settings, mode, selected).map(([, label]) => label);
  if (enabled.length) return "自动采纳分类：" + enabled.join("、") + "。";
  return categories.some(([key]) => settings.rules?.[key] !== "skip")
    ? "无自动采纳分类，可用标签仍需手选。"
    : "所有分类均跳过，不展示候选。";
}

export function ReadingManagement(props: Props) {
  const source = useReadingSettings(props.revision);
  const [draft, setDraft] = usePageState("readingDraft", undefined);
  const guard = useTagInputGuard();
  // 仅清除已确认写入的那份草稿，切页重挂也按对象身份核对。
  const saved = draft && source.writes.saved(draft, source.settings);
  useLayoutEffect(() => {
    if (saved) setDraft((current) => (current === draft ? undefined : current));
  }, [draft, saved, setDraft]);
  const submitting = draft && source.state.draft === draft;
  return (
    <div className="reading-management" {...guard}>
      <ReadingControls source={source} changed={props.changed} draft={draft}>
        {(controls) => (
          <Editor
            {...props}
            {...controls}
            draft={
              saved ||
              (submitting && draft.revision !== controls.settings.revision)
                ? undefined
                : draft
            }
            setDraft={setDraft}
            loading={source.loading}
          />
        )}
      </ReadingControls>
    </div>
  );
}

type Draft = Pick<ReadingSettings, "revision" | "mode" | "authorized">;
function Editor({
  settings,
  busy,
  prepare,
  openRules,
  openDictionary,
  draft,
  setDraft,
  loading,
}: Props &
  Controls & {
    draft?: Draft;
    setDraft: (value?: Draft) => void;
    loading: boolean;
  }) {
  // 修改原词或标签屏蔽也会改变阅读修订。展示原稿供用户核对，不能自动沿用旧授权。
  const stale =
    draft && draft.revision !== settings.revision ? draft : undefined;
  const { mode, authorized: selected } = !stale && draft ? draft : settings;
  function edit(mode: ReadingMode, authorized: TagNamespace[]) {
    setDraft(
      mode === settings.mode &&
        authorized.length === settings.authorized.length &&
        authorized.every((key) => settings.authorized.includes(key))
        ? undefined
        : { revision: settings.revision, mode, authorized },
    );
  }
  function setSelected(authorized: TagNamespace[]) {
    edit(mode, authorized);
  }
  const effective = scope(settings, mode, selected);
  const authorized = effective.map(([key]) => key);
  const dirty =
    mode !== settings.mode ||
    authorized.length !== settings.authorized.length ||
    authorized.some((key) => !settings.authorized.includes(key));
  const restricted = categories
    .filter(([key]) => !authorized.includes(key))
    .map(([, name]) => name);

  return (
    <>
      <section className="tag-settings-panel" aria-label="本库阅读设置">
        <div className="tag-settings-heading">
          <h3>
            本库阅读模式{" "}
            <span className="tag-settings-hint">
              当前 · {modes[settings.mode][0]}
            </span>
          </h3>
          <button
            aria-label="屏蔽管理"
            aria-describedby="reading-block-count"
            onClick={() => openDictionary("屏蔽管理")}
          >
            <Icon name="block" />
            屏蔽管理{" "}
            <span id="reading-block-count" className="tag-settings-hint">
              {loading ? "读取中" : settings.blocks.length + " 个标签"}
            </span>
          </button>
        </div>
        <p role="status">
          {description(settings, settings.mode, settings.authorized)}
        </p>
        {stale && (
          <div role="alert" className="reading-draft">
            <div>本库规则已更新，未套用旧草稿。请核对后继续编辑。</div>
            <p>
              草稿 · {modes[stale.mode][0]} ·{" "}
              {stale.authorized.length
                ? "授权" +
                  stale.authorized
                    .map((key) => categories.find(([ns]) => ns === key)?.[1])
                    .join("、")
                : "无自动授权"}
            </p>
            <div className="tag-presets">
              <button
                onClick={() =>
                  edit(
                    stale.mode,
                    scope(settings, stale.mode, stale.authorized).map(
                      ([key]) => key,
                    ),
                  )
                }
              >
                沿用草稿中可用的设置
              </button>
              <button onClick={() => setDraft(undefined)}>放弃草稿</button>
            </div>
          </div>
        )}
        <div
          className="reading-mode-grid"
          role="radiogroup"
          aria-label="阅读模式"
        >
          {(Object.keys(modes) as ReadingMode[]).map((key) => (
            <label key={key}>
              <input
                aria-label={modes[key][0]}
                type="radio"
                name="reading-mode"
                checked={mode === key}
                onChange={() => {
                  edit(key, key === "manual" ? [] : selected);
                }}
              />
              <strong>
                {modes[key][0]}
                {key === "learning" && " · 推荐"}
              </strong>
              <span className="tag-settings-hint">{modes[key][1]}</span>
            </label>
          ))}
        </div>
        <div className="tag-settings-heading">
          <h3>授权自动采纳常用标签</h3>
          <button onClick={openRules}>
            <Icon name="settings" />
            前往自动打 Tag
          </button>
        </div>
        <p className="tag-settings-hint">
          学习和常用优先模式下，打开详情或标签面板时，只自动加入已授权分类中可靠匹配的常用标签。修改次级
          Tag 不会直接添加标签。
        </p>
        {settings.rules ? (
          <>
            <div className="reading-scope-grid">
              {categories.map(([key, name]) => {
                const rule = settings.rules?.[key];
                return (
                  <label key={key}>
                    <input
                      type="checkbox"
                      aria-label={"授权" + name}
                      disabled={mode === "manual" || rule !== "auto"}
                      checked={authorized.includes(key)}
                      onChange={(e) =>
                        setSelected(
                          e.target.checked
                            ? [...selected, key]
                            : selected.filter((k) => k !== key),
                        )
                      }
                    />
                    {name}
                    <span className="tag-settings-hint">
                      {rule === "skip"
                        ? "跳过"
                        : rule === "pending"
                          ? "仅手选"
                          : mode === "manual"
                            ? "手动模式"
                            : authorized.includes(key)
                              ? "已勾选"
                              : "可授权"}
                    </span>
                  </label>
                );
              })}
            </div>
            <p className="tag-settings-hint">
              {settings.rules.archives ? "包含 ZIP / CBZ" : "不检查 ZIP / CBZ"}
              。更改「自动打
              Tag」中的分类或压缩包规则会影响导入，并清除阅读授权。
            </p>
          </>
        ) : (
          <p className="tag-settings-hint">
            请先在「自动打 Tag」启用本地元数据。启用后仍需单独授权。
          </p>
        )}
        <div className="tag-settings-heading">
          <span>
            {dirty
              ? "保存后 · " + description(settings, mode, selected)
              : "撤权或更换模式均保留已有标签。"}
          </span>
          <div className="tag-presets">
            {dirty && (
              <button onClick={() => setDraft(undefined)}>放弃修改</button>
            )}
            {authorized.length > 0 && (
              <button onClick={() => setSelected([])}>清空授权</button>
            )}
            <button
              className="primary"
              disabled={!dirty || busy}
              onClick={() =>
                prepare(
                  { kind: "configure", mode, authorized },
                  "确认本库阅读设置",
                  "确认保存",
                  <>
                    <p>
                      {modes[mode][0]}模式 ·{" "}
                      {description(settings, mode, selected)}
                    </p>
                    {restricted.length > 0 && (
                      <p>不自动采纳：{restricted.join("、")}。</p>
                    )}
                    {authorized.length > 0 && (
                      <p>
                        今后打开详情或标签面板，仅可靠匹配的常用标签会自动加入该作品。
                        {settings.rules?.archives
                          ? "含 ZIP / CBZ。"
                          : "不含 ZIP / CBZ。"}
                      </p>
                    )}
                    <p>保留已有标签、手动决定和导入规则，不批量补写。</p>
                  </>,
                )
              }
            >
              <Icon name="save" />
              保存阅读设置
            </button>
          </div>
        </div>
      </section>
      <ReadingPreferences
        settings={settings}
        openDictionary={openDictionary}
        dirty={dirty}
        busy={busy}
        loading={loading}
        prepare={prepare}
      />
    </>
  );
}
