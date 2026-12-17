import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

/** What the server did with several paths; one that fails does not stop the rest. */
interface Managed {
  done: number;
  errors: string[];
}

/** A name to ask for, or a deletion to confirm. */
export type Manage =
  | { kind: "rename" | "new_folder"; path: string; name: string }
  | { kind: "delete"; paths: string[]; title: string };

/** Choose a folder of the server and move `paths` there. Whether something was tried. */
export async function moveFiles(paths: string[], start: string): Promise<boolean> {
  const folder = await open({ directory: true, defaultPath: start });
  if (typeof folder !== "string") return false;
  const { errors } = await invoke<Managed>("fs_move", { paths, folder });
  if (errors.length > 0) throw errors.join("\n");
  return true;
}

const S: Record<string, React.CSSProperties> = {
  overlay: {
    position: "fixed", inset: 0, zIndex: 1100, background: "rgba(0,0,0,.5)",
    display: "flex", alignItems: "center", justifyContent: "center",
  },
  dialog: {
    width: 400, maxWidth: "calc(100vw - 32px)", padding: 18, background: "var(--bg-panel)",
    border: "1px solid var(--border)", borderRadius: 8, boxShadow: "0 8px 24px rgba(0,0,0,0.45)",
  },
  title: { fontSize: 14, fontWeight: 500, marginBottom: 12, wordBreak: "break-word" },
  input: {
    width: "100%", padding: "6px 10px", border: "1px solid var(--border)", borderRadius: "var(--radius)",
    background: "var(--bg-input)", color: "var(--text-primary)", fontSize: 13,
  },
  text: { fontSize: 13, color: "var(--text-secondary)", lineHeight: 1.4 },
  error: { marginTop: 8, fontSize: 12, color: "var(--red)", wordBreak: "break-word", whiteSpace: "pre-wrap" },
  buttons: { display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 16 },
  btn: { padding: "4px 10px", borderRadius: "var(--radius)", fontSize: 12, background: "var(--bg-surface)" },
};

/** The window for a file or folder of the server: its name, or deleting it for good. */
export default function ManageFiles({ task, onDone, onClose }: {
  task: Manage;
  /** Something changed; `path` is the new or renamed one. */
  onDone: (path?: string) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [name, setName] = useState(task.kind === "delete" ? "" : task.name);
  const [count, setCount] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (task.kind !== "delete") return;
    invoke<Managed>("fs_count", { paths: task.paths })
      .then((found) => {
        // Not one that cannot be deleted among them.
        if (found.errors.length > 0) setError(found.errors.join("\n"));
        else setCount(found.done);
      })
      .catch((e) => setError(String(e)));
  }, [task]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const run = async (event: React.FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      if (task.kind === "delete") {
        const { done, errors } = await invoke<Managed>("fs_delete", { paths: task.paths });
        if (done > 0 || errors.length === 0) onDone();
        if (errors.length > 0) throw errors.join("\n");
        onClose();
        return;
      }
      const command = task.kind === "rename" ? "fs_rename" : "fs_new_folder";
      const made = await invoke<{ path: string }>(command, { path: task.path, name: name.trim() });
      onDone(made.path);
      onClose();
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  };

  const title = task.kind === "delete" ? `${t("library.folders.delete")}: ${task.title}`
    : task.kind === "rename" ? t("playlist.tabs.rename") : t("web.upload.new_folder");
  return (
    <div style={S.overlay} onMouseDown={(e) => { if (e.target === e.currentTarget && !busy) onClose(); }}>
      <form role="dialog" aria-modal="true" aria-label={title} style={S.dialog} onSubmit={(e) => { void run(e); }}>
        <div style={S.title}>{title}</div>
        {task.kind === "delete"
          ? count !== null && <div style={S.text}>{t("library.folders.deleteText", { files: count })}</div>
          : <input style={S.input} value={name} autoFocus maxLength={200} aria-label={title}
              onFocus={(e) => e.target.select()} onChange={(e) => setName(e.target.value)} />}
        {error && <div style={S.error}>{error}</div>}
        <div style={S.buttons}>
          <button type="button" autoFocus={task.kind === "delete"} style={S.btn} onClick={onClose}>
            {t("library.folders.cancel")}
          </button>
          {task.kind === "delete"
            ? <button type="submit" style={{ ...S.btn, color: "var(--red)" }} disabled={busy || count === null}>
                {t("library.folders.deleteNow")}
              </button>
            : <button type="submit" style={S.btn} disabled={busy || !name.trim()}>
                {task.kind === "rename" ? t("playlist.tabs.rename") : t("web.upload.create")}
              </button>}
        </div>
      </form>
    </div>
  );
}
