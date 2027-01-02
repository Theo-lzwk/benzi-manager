import { useState } from "react";
import { Modal } from "../../components/Feedback";
import { SettingsSwitch } from "../../components/SettingsCards";
import type {
  LocalImportRules,
  LocalImportStatus,
  LocalImportMode,
} from "../../ipc";
import { AutoAcceptSettings } from "./AutoAcceptSettings";

export const categories = [
  ["author", "作者"],
  ["circle", "社团"],
  ["ip", "原作"],
  ["character", "角色"],
  ["language", "语言"],
  ["content", "内容"],
  ["attribute", "属性"],
] as const;

export type Draft = Pick<LocalImportStatus, "enabled" | "rules" | "onScan">;
const presets = ["保守", "推荐", "自动", "自定义"] as const;
type Preset = (typeof presets)[number];
function mode(preset: Preset, key: string): LocalImportMode {
  if (
    preset === "保守" ||
    (preset === "推荐" && (key === "content" || key === "attribute"))
  )
    return "pending";
  return "auto";
}
export function presetName(rules: LocalImportRules): Preset {
  return (
    presets
      .slice(0, 3)
      .find((p) => categories.every(([k]) => rules[k] === mode(p, k))) ??
    "自定义"
  );
}

export function ImportRules({
  preview,
  initial,
  locked,
  save,
  close,
  refresh,
}: {
  preview: boolean;
  initial: Draft;
  locked: boolean;
  save: (value: Draft) => void;
  close: () => void;
  refresh: () => void;
}) {
  const [source, setSource] = useState(true);
  const [draft, setDraft] = useState(initial);
  const { rules, onScan } = draft;
  const [preset, setPreset] = useState<Preset>(() => presetName(rules));
  const dirty =
    onScan !== initial.onScan ||
    JSON.stringify(rules) !== JSON.stringify(initial.rules);
  return (
    <Modal
      className="tag-settings-dialog import-rules"
      title="自动打 Tag 规则"
      onClose={() => {
        if (!locked) close();
      }}
    >
      <h2>自动打 Tag 规则</h2>
      <div className="tag-tabs">
        <button aria-pressed={source} onClick={() => setSource(true)}>
          本地元数据
        </button>
        <button aria-pressed={!source} onClick={() => setSource(false)}>
          文件名与在线
        </button>
      </div>
      {source ? (
        <>
          <div className="tag-settings-filters">
            <label>
              扫描时检查新增作品
              <SettingsSwitch
                label="扫描时检查新增作品"
                checked={onScan}
                disabled={locked}
                onChange={(value) => setDraft({ ...draft, onScan: value })}
              />
            </label>
            <label>
              检查 ZIP / CBZ
              <SettingsSwitch
                label="检查 ZIP / CBZ"
                checked={rules.archives}
                disabled={locked}
                onChange={(archives) =>
                  setDraft({ ...draft, rules: { ...rules, archives } })
                }
              />
            </label>
          </div>
          {preview && rules.archives !== initial.rules.archives && (
            <p className="tag-settings-hint">
              压缩包检查范围已改变。保存后需要重新检查并预览。
            </p>
          )}
          <h3>分类规则</h3>
          <p className="tag-settings-hint">
            修改分类或压缩包范围会影响后续导入，并清除本库的阅读自动采纳授权。需要时请在「阅读中标签」重新确认。
          </p>
          <div className="tag-presets">
            {presets.map((p) => (
              <button
                aria-pressed={preset === p}
                key={p}
                disabled={locked}
                onClick={() => {
                  setPreset(p);
                  if (p === "自定义") return;
                  const next = { ...rules };
                  for (const [k] of categories) next[k] = mode(p, k);
                  setDraft({ ...draft, rules: next });
                }}
              >
                {p}
              </button>
            ))}
          </div>
          <p className="tag-settings-hint">
            {
              {
                保守: "所有分类先加入待选，确认后再添加。",
                推荐: "作者、社团、原作、角色和语言自动采纳，内容和属性待选。",
                自动: "所有分类自动采纳。冲突、屏蔽和手动移除的 Tag 仍受保护。",
                自定义: "为各分类选择处理方式，跳过的分类不导入。",
              }[preset]
            }
          </p>
          <ul className="auto-accept-list local-import-rules">
            {categories.map(([key, label]) => (
              <li key={key}>
                <span>{label}</span>
                <select
                  aria-label={label + "导入方式"}
                  value={rules[key]}
                  disabled={locked}
                  onChange={(e) => {
                    setPreset("自定义");
                    setDraft({
                      ...draft,
                      rules: { ...rules, [key]: e.currentTarget.value },
                    });
                  }}
                >
                  <option value="skip">跳过</option>
                  <option value="pending">待选</option>
                  <option value="auto">自动采纳</option>
                </select>
              </li>
            ))}
          </ul>
        </>
      ) : (
        <AutoAcceptSettings refresh={refresh} />
      )}
      <div className="dialog-actions">
        <button disabled={locked} onClick={close}>
          {dirty ? "放弃修改" : "关闭"}
        </button>
        {source && (
          <button
            className="primary"
            disabled={locked || !dirty}
            onClick={() => save(draft)}
          >
            保存规则
          </button>
        )}
      </div>
    </Modal>
  );
}
