import { bindDesktop } from "../ipc/desktop";
import { sampleDesktop } from "./desktop";
import { expect } from "vitest";

// 桌面组件测试直接挂载 React，跳过了 main 的宿主握手。启动测试另用全新模块。
if (!expect.getState().testPath?.replaceAll("\\", "/").includes("/src/mobile/"))
  bindDesktop(sampleDesktop);
