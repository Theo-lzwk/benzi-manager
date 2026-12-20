import {
  createContext,
  useContext,
  useId,
  type ComponentProps,
  type ReactNode,
} from "react";
import { useSettingsGroup } from "../state/uiPrefs";
import { Icon } from "./Icon";

export const SearchingSettings = createContext(false);
export function SettingsGroup({
  id,
  icon,
  title,
  toggleLabel,
  description,
  children,
}: {
  id: string;
  icon: ComponentProps<typeof Icon>["name"];
  title: string;
  toggleLabel?: string;
  description: string;
  children: ReactNode;
}) {
  const [saved, toggle] = useSettingsGroup(id);
  const searching = useContext(SearchingSettings);
  const expanded = searching || saved;
  const panel = useId();
  const hint = useId();
  const heading = useId();
  return (
    <section className="settings-group" data-group={id}>
      <h3 aria-labelledby={heading}>
        <button
          type="button"
          className="settings-group-toggle"
          aria-expanded={expanded}
          aria-controls={panel}
          aria-labelledby={toggleLabel ? undefined : heading}
          aria-label={toggleLabel}
          aria-describedby={hint}
          disabled={searching}
          onClick={toggle}
        >
          <span className="settings-group-icon">
            <Icon name={icon} />
          </span>
          <span className="settings-group-copy">
            <span id={heading}>{title}</span>
            <span className="settings-group-description" id={hint}>
              {description}
            </span>
          </span>
          <Icon name="chevron" className="settings-group-chevron" />
        </button>
      </h3>
      <div className="settings-group-body" id={panel} hidden={!expanded}>
        {children}
      </div>
    </section>
  );
}

export function SettingsSubgroup({
  id,
  parent,
  summary,
  children,
}: {
  id: string;
  parent: ReactNode;
  summary: string;
  children: ReactNode;
}) {
  const [saved, toggle] = useSettingsGroup("sub:" + id);
  const searching = useContext(SearchingSettings);
  const expanded = searching || saved;
  const panel = useId();
  const label = "展开或收起" + summary + "子设置";
  return (
    <div className="settings-subgroup">
      <div className="settings-parent">
        {parent}
        <button
          type="button"
          className="icon-action"
          aria-label={label}
          title={label}
          aria-controls={panel}
          aria-expanded={expanded}
          disabled={searching}
          onClick={toggle}
        >
          <Icon name={expanded ? "chevron" : "next"} />
        </button>
      </div>
      <div className="settings-sublist" id={panel} hidden={!expanded}>
        {children}
      </div>
    </div>
  );
}

export function SettingsRow({
  title,
  description,
  htmlFor,
  labelledBy,
  descriptionId,
  keywords,
  pref,
  trailing,
  children,
}: {
  title: ReactNode;
  description: ReactNode;
  htmlFor?: string;
  labelledBy?: string;
  descriptionId?: string;
  keywords?: string;
  pref?: string;
  trailing?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="settings-field" data-pref={pref} data-keywords={keywords}>
      <div className="settings-field-copy">
        {htmlFor ? (
          <label htmlFor={htmlFor} id={labelledBy}>
            {title}
          </label>
        ) : (
          <span id={labelledBy}>{title}</span>
        )}
        <p id={descriptionId}>{description}</p>
      </div>
      <div className="settings-field-control">{children}</div>
      {trailing && <div className="settings-field-trailing">{trailing}</div>}
    </div>
  );
}

export function SettingsSwitch({
  label,
  checked,
  onChange,
  ...attributes
}: {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
  "aria-describedby"?: string;
  "aria-invalid"?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      className="settings-switch"
      aria-label={label}
      aria-checked={checked}
      {...attributes}
      onClick={() => onChange(!checked)}
    >
      <span className="settings-switch-track" aria-hidden="true" />
      <span aria-hidden="true">{checked ? "开" : "关"}</span>
    </button>
  );
}
