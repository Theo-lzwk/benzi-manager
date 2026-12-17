import { Icon } from "../../components/Icon";
import { useRef, useState, type ReactNode } from "react";
import type { DuplicateMember } from "../../ipc";
import { EditionPages } from "../../components/EditionPages";
import { useUiPref } from "../../state/uiPrefs";

const sizes = { medium: 122, small: 84, large: 184 };

export function Comparison({
  members,
  header,
  back,
}: {
  members: DuplicateMember[];
  header: (m: DuplicateMember) => ReactNode;
  back: () => void;
}) {
  const [size, setSize] = useUiPref("duplicates.size");
  const [linked, link] = useState(true);
  const columns = useRef<HTMLDivElement>(null);
  const positions = useRef(new WeakMap<Element, number>());
  function sync(el: HTMLDivElement) {
    const expected = positions.current.get(el);
    positions.current.delete(el);
    const range = el.scrollHeight - el.clientHeight;
    if (!linked || expected === el.scrollTop || range <= 0) return;
    const ratio = el.scrollTop / range;
    columns.current
      ?.querySelectorAll<HTMLElement>(".comparison-pages")
      .forEach((other) => {
        if (other === el) return;
        other.scrollTop =
          ratio * Math.max(0, other.scrollHeight - other.clientHeight);
        positions.current.set(other, other.scrollTop);
      });
  }
  return (
    <section className="comparison" aria-label="版本对比">
      <div className="duplicate-actions">
        <button
          className="icon-action comparison-back"
          aria-label="返回"
          title="返回"
          type="button"
          onClick={back}
        >
          <Icon name="previous" />
        </button>
        <div role="group" aria-label="缩略图大小">
          {(
            [
              ["small", "小", "gridSmall"],
              ["medium", "中", "gridMedium"],
              ["large", "大", "gridLarge"],
            ] as const
          ).map(([key, label, icon]) => (
            <button
              className="icon-action"
              aria-label={label + "缩略图"}
              title={label + "缩略图"}
              type="button"
              aria-pressed={size === key}
              key={key}
              onClick={() => setSize(key)}
            >
              <Icon name={icon} />
            </button>
          ))}
        </div>
        <label>
          <input
            type="checkbox"
            checked={linked}
            onChange={(e) => link(e.target.checked)}
          />
          同步滚动
        </label>
      </div>
      <div className="comparison-columns" ref={columns}>
        {members.map((m) => (
          <section key={m.editionId} className="comparison-column">
            {header(m)}
            <EditionPages id={m.editionId} size={sizes[size]} sync={sync} />
          </section>
        ))}
      </div>
    </section>
  );
}
