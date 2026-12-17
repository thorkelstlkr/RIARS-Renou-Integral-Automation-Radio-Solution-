/** `@tauri-apps/plugin-dialog` for the web console. `open` chooses among the server's
 *  own folders; `save` only answers the name, and the browser saves the file. */
import { createRoot } from "react-dom/client";
import PathPicker from "../src/PathPicker";

interface OpenOptions {
  directory?: boolean;
  multiple?: boolean;
  /** A folder: where the choice starts. */
  defaultPath?: string;
  filters?: { name: string; extensions: string[] }[];
}

export function open(options: OpenOptions = {}): Promise<string | string[] | null> {
  return new Promise((resolve) => {
    const box = document.createElement("div");
    document.body.append(box);
    const root = createRoot(box);
    const done = (path: string | null) => {
      root.unmount();
      box.remove();
      resolve(path === null ? null : options.multiple ? [path] : path);
    };
    root.render(<PathPicker directory={options.directory ?? false} start={options.defaultPath} onDone={done} />);
  });
}

export const save = async (options: { defaultPath?: string; filters?: unknown } = {}): Promise<string | null> =>
  options.defaultPath?.split(/[\\/]/).pop() ?? "riars.csv";
