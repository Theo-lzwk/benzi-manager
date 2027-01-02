import { Icon } from "../../components/Icon";
import { SettingsSwitch } from "../../components/SettingsCards";
import { commands } from "../../ipc";
import { refreshGloss } from "../../components/GlossTitle";
import { useFeedback } from "../../state/feedback";
import { useId, useState } from "react";

import { useUiPref } from "../../state/uiPrefs";

const densities = [
  ["auto", "自动", "display"],
  ["8", "小（约 4×8）", "gridSmall"],
  ["6", "中（约 3×6）", "gridMedium"],
  ["5", "大（约 2×5）", "gridLarge"],
] as const;

const fits = [
  ["crop", "裁切填满"],
  ["contain", "完整显示"],
] as const;

export function DisplayOptions() {
  const [density, setDensity] = useUiPref("gridDensity");
  const [fit, setFit] = useUiPref("coverFit");
  const [titleOnly, setTitleOnly] = useUiPref("display.titleOnly");
  const [gloss, setGloss] = useUiPref("display.katakanaGloss");
  const { report } = useFeedback();
  const [busy, setBusy] = useState(false);
  async function toggleGloss(enabled: boolean) {
    if (busy) return;
    setBusy(true);
    try {
      const { source } = await commands.glossSettingsGet();
      const saved = await commands.glossSettingsSet({ enabled, source });
      setGloss(saved.enabled ? "true" : "false");
      refreshGloss();
    } catch (e) {
      report(e);
    } finally {
      setBusy(false);
    }
  }
  const id = useId();

  return (
    <div className="display-options">
      <div>
        净化标题（隐藏括号内 Tag）{" "}
        <SettingsSwitch
          label="净化标题（隐藏括号内 Tag）"
          checked={titleOnly === "true"}
          onChange={(v) => setTitleOnly(v ? "true" : "false")}
        />
      </div>
      <div>
        片假名终结者{" "}
        <SettingsSwitch
          label="片假名终结者"
          checked={gloss === "true"}
          onChange={(v) => void toggleGloss(v)}
        />
      </div>
      <fieldset>
        <legend>封面密度</legend>
        <div className="density-options">
          {densities.map(([value, label, icon]) => (
            <label key={value} title={label} data-density={value}>
              <input
                type="radio"
                aria-label={label}
                name={id + "-density"}
                checked={density === value}
                data-popover-focus={density === value ? "" : undefined}
                onChange={() => setDensity(value)}
              />
              <Icon name={icon} />
              {value === "auto" && label}
            </label>
          ))}
        </div>
      </fieldset>
      <fieldset>
        <legend>封面显示</legend>
        {fits.map(([value, label]) => (
          <label key={value}>
            <input
              type="radio"
              name={id + "-fit"}
              checked={fit === value}
              onChange={() => setFit(value)}
            />
            {label}
          </label>
        ))}
      </fieldset>
    </div>
  );
}
