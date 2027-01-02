import { isFrozen } from "../ipc/desktop";

// 设置和笔记都可能先进入前端队列。宿主只能等待已经发出的命令。
const pending = new Set<Promise<unknown>>();

export function trackWrite<T>(write: Promise<T>) {
  pending.add(write);
  const done = () => pending.delete(write);
  void write.then(done, done);
  return write;
}

export async function finishWrites() {
  while (pending.size) {
    if (isFrozen()) throw new Error("当前资料库已冻结");
    await Promise.all(pending);
  }
}
