/** `@tauri-apps/api/window` for the web console: closing the window is signing out. */
import { leave, slug } from "../src/hosted";
import { setToken, SIGNED_OUT } from "../src/http";

export const getCurrentWindow = () => ({
  close: async (): Promise<void> => {
    if (slug) { await leave(); return; }
    setToken(null);
    window.dispatchEvent(new Event(SIGNED_OUT));
  },
});
