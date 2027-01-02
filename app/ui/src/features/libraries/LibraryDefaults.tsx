import { useState } from "react";
import { Modal } from "../../components/Feedback";
import { SettingsRow } from "../../components/SettingsCards";
import { useFeedback } from "../../state/feedback";
import {
  inheritedNames,
  prefKey,
  uiPrefix,
  type InheritedName,
} from "../../state/preferenceKeys";
import {
  clearUiOverride,
  uiPrefValues,
  writeUiDefault,
  writeUiPref,
  type PrefValue,
} from "../../state/uiPrefs";
import { accentLabels } from "../../theme/accent";
import { useCurrentLibraryName, useCurrentLibrary } from "./LibraryMenu";
import { desktop } from "../../ipc/desktop";

const labels: Record<InheritedName, string> = {
  theme: "主题",
  accent: "主题色",
  "reader.direction": "阅读方向",
  "reader.fit": "缩放方式",
  "reader.spread": "页面布局",
  "reader.coverAlone": "封面单独",
  "reader.animation": "翻页动画",
  "reader.sideButtons": "鼠标侧键",
  "reader.showAds": "显示广告页",
  "reader.pinned": "固定工具栏",
};
const options: Record<string, string> = {
  ...accentLabels,
  true: "开启",
  false: "关闭",
  dark: "深色",
  light: "浅色",
  ltr: "从左到右",
  rtl: "从右到左",
  window: "适应窗口",
  width: "适应宽度",
  original: "原始大小",
  single: "单页",
  double: "双页",
  back: "返回",
  page: "翻页",
};

function read(key: string) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function Preference({
  name,
  theme,
}: {
  name: InheritedName;
  theme: string | null;
}) {
  const { report } = useFeedback();
  const [, changed] = useState(0);
  const values: readonly string[] = uiPrefValues[name];
  const fallback =
    values.find((v) => v === read(uiPrefix + "default." + name)) ?? values[0];
  const local = values.find((v) => v === read(prefKey(name))) ?? "";
  function control(shared: boolean) {
    const label = shared ? "全局默认" : "本库覆盖";
    return (
      <select
        aria-label={labels[name] + " · " + label}
        value={shared ? fallback : local}
        onChange={(event) => {
          const choice = event.target.value as PrefValue<InheritedName>;
          try {
            if (shared) writeUiDefault(name, choice);
            else if (choice) writeUiPref(name, choice);
            else clearUiOverride(name);
            changed((n) => n + 1);
          } catch (error) {
            report(error);
          }
        }}
      >
        {!shared && (
          <option value="">
            {name === "theme" && theme
              ? "资料库主题 · " + options[theme]
              : "跟随全局"}
          </option>
        )}
        {values.map((value) => (
          <option key={value} value={value}>
            {options[value]}
          </option>
        ))}
      </select>
    );
  }
  return (
    <div className="catalog-setting">
      <span>{labels[name]}</span>
      {control(true)}
      {control(false)}
    </div>
  );
}

export function LibraryDefaults() {
  const [open, setOpen] = useState(false);
  const current = useCurrentLibrary();
  const name = useCurrentLibraryName();
  return (
    <>
      <SettingsRow
        title="资料库偏好"
        description="设置全局默认和本库覆盖。下方主题、主题色和阅读器选项只修改本库。"
      >
        <button type="button" onClick={() => setOpen(true)}>
          管理默认值
        </button>
      </SettingsRow>
      {open && (
        <Modal
          title="资料库偏好"
          onClose={() => setOpen(false)}
          className="catalog-dialog"
        >
          <div className="catalog-head">
            <h2>资料库偏好</h2>
            <button type="button" onClick={() => setOpen(false)}>
              完成
            </button>
          </div>
          <div className="catalog-body">
            <p className="muted">
              更改即时生效。全局默认适用于未单独设置的资料库。本库覆盖只用于
              {current ? "「" + name + "」" : "当前库"}
              。如需取消资料库主题，请在管理资料库中编辑。
            </p>
            <div className="catalog-setting">
              <strong>选项</strong>
              <strong>全局默认</strong>
              <strong>本库覆盖</strong>
            </div>
            {inheritedNames.map((name) => (
              <Preference
                key={name}
                name={name}
                theme={current ? current.appearance.theme : desktop().theme}
              />
            ))}
          </div>
        </Modal>
      )}
    </>
  );
}
