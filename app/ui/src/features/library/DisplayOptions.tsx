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
