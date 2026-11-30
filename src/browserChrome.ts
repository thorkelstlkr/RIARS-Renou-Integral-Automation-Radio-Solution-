/**
 * The window is a web view: without this, a right-click shows the browser's own menu
 * (Back, Reload, Save as, Print…) and some browser keys reload or print the program.
 * RIARS has its own menus, so the browser's are switched off. Text fields keep their
 * Cut / Copy / Paste menu. In development (`npm run tauri dev`) everything stays on,
 * so the inspector is still reachable.
 */

/** Fields where the cut / copy / paste menu is useful. */
function isEditable(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  if (target instanceof HTMLTextAreaElement) return !target.disabled && !target.readOnly;
  if (target instanceof HTMLInputElement) {
    const textual = ["text", "search", "url", "email", "tel", "password", "number", ""];
    return textual.includes(target.type) && !target.disabled && !target.readOnly;
  }
  return false;
}

/**
 * Browser keys that reload, print, search the page or go back. Only their default
 * action is cancelled: RIARS's own shortcuts on the same keys (F5 plays, F7 stops)
 * still run.
 */
function isBrowserKey(e: KeyboardEvent): boolean {
  const key = e.key.toLowerCase();
  const ctrl = e.ctrlKey || e.metaKey;
  if (key === "f5" || key === "f3" || key === "f7" || key === "browserback" || key === "browserforward") return true;
  if (e.altKey && (key === "arrowleft" || key === "arrowright")) return true;
  if (ctrl && ["r", "p", "u", "f", "g", "j"].includes(key)) return true;
  if (ctrl && e.shiftKey && ["i", "c"].includes(key)) return true;
  return false;
}

export function hideBrowserChrome(): void {
  if (import.meta.env.DEV) return;
  // Bubble phase: the program's own context menus run first and call preventDefault
  // themselves; this catches everything else.
  window.addEventListener("contextmenu", (e) => {
    if (!isEditable(e.target)) e.preventDefault();
  });
  window.addEventListener("keydown", (e) => {
    if (isBrowserKey(e)) e.preventDefault();
  }, { capture: true });
}
