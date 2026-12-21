import { SettingsSwitch } from "../../components/SettingsCards";
import { useId } from "react";
import { Icon } from "../../components/Icon";
import { ToolbarPopover } from "../../components/ToolbarPopover";
import { useUiPref } from "../../state/uiPrefs";

const densities = [
  ["auto", "自动"],
  ["5", "大（约 2×5）"],
  ["6", "中（约 3×6）"],
  ["8", "小（约 4×8）"],
] as const;

const fits = [
  ["crop", "裁切填满"],
  ["contain", "完整显示"],
] as const;

export function DisplayOptions() {
  const [density, setDensity] = useUiPref("gridDensity");
  const [fit, setFit] = useUiPref("coverFit");
  const [titleOnly, setTitleOnly] = useUiPref("display.titleOnly");
  const id = useId();

  return (
    <ToolbarPopover
      label="显示"
      tooltip="显示选项"
      className="icon-button"
      trigger={<Icon name="display" />}
    >
      {() => (
        <div className="display-options">
          <div>
            净化标题（隐藏括号内标签）{" "}
            <SettingsSwitch
              label="净化标题（隐藏括号内标签）"
              checked={titleOnly === "true"}
              onChange={(v) => setTitleOnly(v ? "true" : "false")}
            />
          </div>
          <fieldset>
            <legend>封面密度</legend>
            {densities.map(([value, label]) => (
              <label key={value}>
                <input
                  type="radio"
                  name={id + "-density"}
                  checked={density === value}
                  data-popover-focus={density === value ? "" : undefined}
                  onChange={() => setDensity(value)}
                />
                {label}
              </label>
            ))}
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
      )}
    </ToolbarPopover>
  );
}
