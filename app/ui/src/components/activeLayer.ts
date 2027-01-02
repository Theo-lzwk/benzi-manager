export function activeLayer(modal?: HTMLDialogElement | null) {
  // 跨端设置也有独立的原生 dialog。没有登记时只认获焦或唯一的窗口。
  const dialogs = document.querySelectorAll<HTMLDialogElement>("dialog[open]");
  const dialog =
    modal ??
    document.activeElement?.closest<HTMLDialogElement>("dialog[open]") ??
    (dialogs.length === 1 ? dialogs[0] : undefined);
  // 冻结期间不能向旧窗口派发合成事件。新 showModal 的询问不继承 body.inert。
  if (dialog) return dialog.inert ? undefined : dialog;
  if (!dialogs.length && !document.body.inert) return document;
}

// 菜单和补全复用各自的 Escape 处理，原生对话框通过 cancel 关闭。
export function dismissLayer(root: HTMLDialogElement | Document | undefined) {
  if (!root) return true;
  const layer =
    root.querySelector(".quick-rating") ??
    Array.from(root.querySelectorAll(".context-menu")).at(-1) ??
    root.querySelector(".reading-tags [data-selecting]") ??
    root.querySelector(".tag-suggestions")?.previousElementSibling ??
    root.querySelector('.top-status [aria-expanded="true"]') ??
    root.querySelector('.toolbar-popover [aria-expanded="true"]');
  if (layer) {
    layer.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "Escape",
        bubbles: true,
        cancelable: true,
      }),
    );
    return true;
  }
  if (root === document) {
    const back = document.querySelector<HTMLButtonElement>(".comparison-back");
    back?.click();
    return !!back;
  }
  root.dispatchEvent(new Event("cancel", { cancelable: true }));
  return true;
}

// 打开模态框时焦点会先进入新框。此时底层菜单不能抢走新框的点击或焦点。
export function inOtherDialog(
  target: EventTarget | null,
  owner: Element | null,
) {
  const dialog = target instanceof Element ? target.closest("dialog") : null;
  return !!dialog && dialog !== owner?.closest("dialog");
}
