import type { ReactNode } from "react";
import { Icon } from "./Icon";
export function BrowseToolbar({
  title,
  label,
  children,
}: {
  title?: string;
  label: string;
  children: ReactNode;
}) {
  return (
    <div
      className={title ? "library-toolbar page-heading" : "library-toolbar"}
      role="group"
      aria-label={label}
    >
      {title && <h2>{title}</h2>}
      {children}
    </div>
  );
}
export function BrowseSearch({
  label,
  value,
  change,
}: {
  label: string;
  value: string;
  change: (value: string) => void;
}) {
  return (
    <div className="search-box">
      <Icon name="search" />
      <input
        type="search"
        placeholder={label}
        aria-label={label}
        value={value}
        onChange={(e) => change(e.target.value)}
      />
    </div>
  );
}
export function MultiSelectButton({
  active,
  toggle,
}: {
  active: boolean;
  toggle: () => void;
}) {
  return (
    <button
      type="button"
      className="icon-button"
      title="多选"
      aria-label="多选"
      aria-pressed={active}
      onClick={toggle}
    >
      <Icon name="multiSelect" />
    </button>
  );
}
export function ViewButtons({
  list,
  change,
}: {
  list: boolean;
  change: (v: boolean) => void;
}) {
  return (
    <div className="view-switch" role="group" aria-label="视图">
      <button
        title="封面墙"
        aria-label="封面墙"
        aria-pressed={!list}
        onClick={() => change(false)}
      >
        <Icon name="library" />
      </button>
      <button
        title="文字列表"
        aria-label="文字列表"
        aria-pressed={list}
        onClick={() => change(true)}
      >
        <Icon name="list" />
      </button>
    </div>
  );
}
