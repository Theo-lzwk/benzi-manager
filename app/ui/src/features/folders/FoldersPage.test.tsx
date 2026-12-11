import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { FolderNodeDto, RootDto } from "../../ipc";
import { FoldersPage } from "./FoldersPage";

afterEach(() => {
  cleanup();
  clearMocks();
});

test("每条建议显示为独立标签，采用时提交清理后的系列名", async () => {
  const root: RootDto = {
    id: 1,
    volumeId: 1,
    displayName: "合成根",
    path: null,
    lastKnownPath: "",
    online: true,
    enabled: true,
    editionCount: 2,
    missingCount: 0,
    lastFullScanAt: null,
    lastCheckAt: null,
    scanning: false,
  };
  const name = "［模拟社团（模拟画师）］ 雪原札记 （１－２）";
  const node: FolderNodeDto = {
    rootId: root.id,
    relPath: name,
    name,
    kind: "category",
    bookCount: 2,
    hasChildren: false,
    rule: null,
    suggested: { meaning: "series", value: "雪原札记", source: "suggested" },
    suggestedTags: ["circle:模拟社团", "author:模拟画师"],
  };
  const save = vi.fn();
  mockIPC((command, payload) => {
    if (command === "folders_list") return [node];
    if (command === "folder_rule_set") {
      save(payload);
      return 1;
    }
  });

  render(<FoldersPage roots={[root]} revision={0} />);
  const suggestions = await screen.findByRole("list", { name: "建议" });
  expect(suggestions.classList.contains("folder-suggestions")).toBe(true);
  expect(
    within(suggestions)
      .getAllByRole("listitem")
      .map((label) => label.textContent),
  ).toEqual(["建议：系列：雪原札记", "社团：模拟社团", "作者：模拟画师"]);
  expect(screen.getByText(name).getAttribute("title")).toBe(name);
  expect(screen.getByText("2 本").classList.contains("folder-count")).toBe(
    true,
  );
  expect(save).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "采用" }));
  await waitFor(() =>
    expect(save).toHaveBeenCalledWith({
      args: {
        rootId: root.id,
        relPath: node.relPath,
        meaning: "series",
        value: "雪原札记",
      },
    }),
  );
});
