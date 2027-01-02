import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { TagChip } from "./TagChip";

afterEach(cleanup);
const label = "SyntheticLabel".repeat(80);
const button = (name: string) => screen.getByRole("button", { name });

test("编辑入口明确本库影响范围，点击不筛选或移除", () => {
  const edit = vi.fn(),
    remove = vi.fn(),
    activate = vi.fn();
  render(
    <TagChip
      variant="removable"
      kind="work"
      tagId={7}
      label="旅行"
      workCount={37}
      automatic={false}
      highlighted={false}
      busy={false}
      onEdit={edit}
      onActivate={activate}
      onRemove={remove}
    />,
  );
  const title = "修改本库标签「旅行」，影响 37 部作品";
  const pencil = button(title);
  expect(pencil.title).toBe(title);
  expect(pencil.querySelector("svg")?.dataset.icon).toBe("edit");
  pencil.focus();
  for (const key of ["Enter", " "]) {
    expect(fireEvent.keyDown(pencil, { key, repeat: true })).toBe(false);
    fireEvent.keyUp(pencil, { key });
    expect(fireEvent.keyDown(pencil, { key })).toBe(true);
    fireEvent.keyUp(pencil, { key });
  }
  expect(document.activeElement).toBe(pencil);
  expect(edit).not.toHaveBeenCalled();
  fireEvent.click(pencil);
  expect(edit).toHaveBeenCalledOnce();
  expect(remove).not.toHaveBeenCalled();
  expect(activate).not.toHaveBeenCalled();
});

test("只读标签保留完整提示，只有一个可聚焦的筛选动作", () => {
  const filter = vi.fn();
  render(
    <TagChip
      variant="readonly"
      name="示例"
      label={label}
      onActivate={filter}
    />,
  );
  const link = button("筛选 Tag 示例");
  expect(screen.getAllByRole("button")).toHaveLength(1);
  expect(link.title).toBe(label);
  link.focus();
  expect(document.activeElement).toBe(link);
  fireEvent.click(link);
  expect(filter).toHaveBeenCalledOnce();
});

test("移除筛选、清除搜索与删除作品标签互不串扰", () => {
  const open = vi.fn(),
    filter = vi.fn(),
    remove = vi.fn(),
    clear = vi.fn(),
    del = vi.fn();
  render(
    <>
      <TagChip
        variant="removable"
        kind="filter"
        title={"包含 " + label}
        label={label}
        onActivate={open}
        onRemove={remove}
      />
      <TagChip
        variant="removable"
        kind="search"
        title="搜索：示例"
        label="搜索：示例"
        onActivate={clear}
        onRemove={clear}
      />
      <TagChip
        variant="removable"
        kind="work"
        tagId={1}
        automatic
        highlighted
        busy={false}
        label="示例"
        onActivate={filter}
        onRemove={del}
      />
    </>,
  );
  fireEvent.click(screen.getByTitle("包含 " + label));
  fireEvent.click(button("筛选 Tag 示例"));
  expect(open).toHaveBeenCalledOnce();
  expect(filter).toHaveBeenCalledOnce();
  expect(remove).not.toHaveBeenCalled();
  fireEvent.click(button("移除条件 包含 " + label));
  expect(remove).toHaveBeenCalledOnce();
  expect(clear).not.toHaveBeenCalled();
  fireEvent.click(button("移除条件 搜索：示例"));
  expect(clear).toHaveBeenCalledOnce();
  expect(del).not.toHaveBeenCalled();
  const close = button("删除 Tag 示例");
  close.focus();
  expect(document.activeElement).toBe(close);
  fireEvent.click(close);
  expect(del).toHaveBeenCalledOnce();
  expect(remove).toHaveBeenCalledOnce();
  expect(filter).toHaveBeenCalledOnce();
  expect(open).toHaveBeenCalledOnce();
});

test.each([true, false])(
  "建议标签保留接受、忽略和防重复快捷键，摘要模式 %s",
  (summary) => {
    const decide = vi.fn();
    render(
      <ul>
        <TagChip
          variant="pending"
          name="示例"
          label={label}
          lowConfidence
          summary={summary}
          busy={false}
          onDecide={decide}
        />
      </ul>,
    );
    expect(screen.getByTitle(label).textContent).toBe(label);
    expect(screen.getByRole("listitem").dataset.lowConfidence).toBe("true");
    const accept = button("接受建议 示例");
    accept.focus();
    expect(document.activeElement).toBe(accept);
    fireEvent.keyDown(accept, { key: "Enter" });
    fireEvent.keyDown(accept, { key: "Delete", repeat: true });
    fireEvent.keyDown(accept, { key: "Delete" });
    fireEvent.click(accept);
    fireEvent.click(button(summary ? "忽略建议 示例" : "拒绝建议 示例"));
    expect(decide.mock.calls).toEqual([[true], [false], [true], [false]]);
  },
);

test("长条件显示省略号，长建议可换行且不挤压按钮", async () => {
  const { styles } = await vi.importActual<{ styles: string }>(
    "../styles/loadCss.mjs",
  );
  const noop = vi.fn();
  render(
    <>
      {/* happy-dom 不能展开含主题变量的边框简写，镜像其原始值。 */}
      <style>{styles.replace(/^(\s*)border:/gm, "$1--test-border:")}</style>
      <div className="library-page">
        <div className="filter-chips">
          <TagChip
            variant="removable"
            kind="search"
            title={label}
            label={label}
            onActivate={noop}
            onRemove={noop}
          />
        </div>
      </div>
      <ul>
        <TagChip
          variant="removable"
          kind="work"
          automatic
          highlighted={false}
          tagId={5}
          label="已采纳"
          busy={false}
          onActivate={noop}
          onRemove={noop}
        />
      </ul>
      <ul className="suggestion-tags">
        <TagChip
          variant="pending"
          summary={false}
          lowConfidence
          name="示例"
          label={label}
          busy={false}
          onDecide={noop}
        />
      </ul>
    </>,
  );
  const search = getComputedStyle(button(label));
  expect(search.whiteSpace).toBe("nowrap");
  expect(search.textOverflow).toBe("ellipsis");
  const [accepted, pending] = screen.getAllByRole("listitem");
  expect(
    getComputedStyle(accepted).getPropertyValue("--test-border"),
  ).toContain("solid");
  expect(getComputedStyle(accepted).borderStyle).not.toBe("dashed");
  expect(getComputedStyle(pending).borderStyle).toBe("dashed");
  expect(
    getComputedStyle(screen.getByText(label, { selector: "span" }))
      .overflowWrap,
  ).toBe("anywhere");
  expect(getComputedStyle(button("接受建议 示例")).flexShrink).toBe("0");
  expect(getComputedStyle(button("移除条件 " + label)).flexShrink).toBe("0");
});
