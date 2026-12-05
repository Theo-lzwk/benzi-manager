import {
  createContext,
  useCallback,
  useContext,
  useLayoutEffect,
  useState,
  type ReactNode,
} from "react";

const minimumDigits = 4;
const CountWidthContext = createContext<{
  digits: number;
  grow?: (digits: number) => void;
}>({ digits: minimumDigits });

export function WorkCountWidth({ children }: { children: ReactNode }) {
  const [digits, setDigits] = useState(minimumDigits);
  const grow = useCallback(
    (visibleDigits: number) =>
      setDigits((current) => Math.max(current, visibleDigits)),
    [],
  );
  return (
    <CountWidthContext.Provider value={{ digits, grow }}>
      {children}
    </CountWidthContext.Provider>
  );
}

export function WorkCount({ count }: { count?: number }) {
  const { digits, grow } = useContext(CountWidthContext);
  const visibleDigits = String(count ?? 0).length;
  useLayoutEffect(() => {
    if (visibleDigits > digits) grow?.(visibleDigits);
  }, [digits, grow, visibleDigits]);
  return (
    <span
      className="work-count"
      style={{ minWidth: Math.max(digits, visibleDigits) + "ch" }}
      role={count ? "img" : undefined}
      aria-label={count ? count + " 本" : undefined}
      aria-hidden={count ? undefined : true}
    >
      {count || null}
    </span>
  );
}

export function CountedOption({
  label,
  count,
  selected,
  truncate,
}: {
  label: string;
  count?: number;
  selected?: boolean;
  truncate?: boolean;
}) {
  return (
    <span className="counted-option" data-empty={count === 0 && !selected}>
      <span
        className="counted-option-label"
        title={label}
        style={
          truncate
            ? {
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }
            : undefined
        }
      >
        {label}
      </span>
      <WorkCount count={count} />
    </span>
  );
}
