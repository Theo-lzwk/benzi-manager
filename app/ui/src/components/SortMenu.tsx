import { ToolbarPopover } from "./ToolbarPopover";

export type SortOption<T extends string> = {
  value: T;
  label: string;
  disabled?: boolean;
};

export function SortMenu<T extends string>({
  label,
  value,
  options,
  onChange,
  disabled = false,
  className,
}: {
  label: string;
  value: T;
  options: readonly SortOption<T>[];
  onChange: (value: T) => void;
  disabled?: boolean;
  className?: string;
}) {
  const active = options.find((item) => item.value === value) ?? options[0];
  const triggerText = active?.label ?? "";

  return (
    <ToolbarPopover
      label={label}
      ariaLabel={triggerText ? `${label}：${triggerText}` : label}
      className={
        className ? `sort-menu-trigger ${className}` : "sort-menu-trigger"
      }
      trigger={triggerText}
      icon="sort"
      trailingIcon="chevron"
      menu
      fitViewport
      checkable
      disabled={disabled}
    >
      {(close) =>
        options.map((option) => {
          const checked = option.value === value;
          return (
            <button
              type="button"
              role="menuitemradio"
              aria-checked={checked}
              data-popover-focus={checked || undefined}
              tabIndex={-1}
              key={option.value}
              disabled={option.disabled}
              onClick={() => {
                close();
                if (option.value !== value) onChange(option.value);
              }}
            >
              {option.label}
            </button>
          );
        })
      }
    </ToolbarPopover>
  );
}
