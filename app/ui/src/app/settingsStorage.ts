import { commands, type Settings } from "../ipc";
import { trackWrite } from "../state/pendingWrites";

let pending: Promise<unknown> = Promise.resolve();

export function readSettings() {
  return pending.then(commands.settingsGet);
}

export function updateSettings(edit: (current: Settings) => Settings) {
  // 两个设置页面共用整份设置的写入命令，切换页面时也按顺序更新。
  const saved = readSettings().then((current) =>
    commands.settingsSet(edit(current)),
  );
  pending = saved.catch(() => {});
  return trackWrite(saved);
}
