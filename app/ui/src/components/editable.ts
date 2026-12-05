const editableSelector = [
  "input",
  "textarea",
  '[contenteditable=""]',
  '[contenteditable="true" i]',
  '[contenteditable="plaintext-only" i]',
  '[contenteditable="false" i]',
].join(",");

const textInputTypes = new Set([
  "text",
  "search",
  "url",
  "tel",
  "email",
  "password",
  "number",
]);

export function hasEditingMenu(target: EventTarget | null) {
  const element =
    target instanceof Element ? target.closest(editableSelector) : null;
  if (element instanceof HTMLInputElement)
    return (
      !element.disabled && !element.readOnly && textInputTypes.has(element.type)
    );
  if (element instanceof HTMLTextAreaElement)
    return !element.disabled && !element.readOnly;
  return (
    element !== null &&
    element.getAttribute("contenteditable")?.toLowerCase() !== "false"
  );
}

export function suppressBrowserMenu(event: MouseEvent) {
  if (!hasEditingMenu(event.target)) event.preventDefault();
}
