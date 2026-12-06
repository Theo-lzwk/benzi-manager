import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { FolderNodeDto, RootDto } from "../../ipc";
import { FoldersPage } from "./FoldersPage";

afterEach(() => {
  cleanup();
  clearMocks();
});

test("显示合成系列名和署名标签，采用时提交清理后的系列名", async () => {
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
  await screen.findByText(
    "建议：系列 · 雪原札记 · circle:模拟社团 · author:模拟画师",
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
