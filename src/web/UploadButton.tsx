import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { Folder } from "lucide-react";
import Dialog from "../menu/Dialog";
import { isHosted } from "../platform";

const EXTENSIONS = ["mp3", "flac", "wav", "ogg", "aac", "m4a"];

interface Item {
  id: number;
  name: string;
  state: "waiting" | "sending" | "done" | "error";
  text?: string;
}

const S: Record<string, React.CSSProperties> = {
  btn: { padding: "6px 12px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 13 },
  folder: {
    display: "flex", alignItems: "center", gap: 8, width: "100%", padding: "8px 12px", marginBottom: 12, textAlign: "start",
    border: "1px solid var(--border)", borderRadius: "var(--radius)", fontFamily: "var(--font-mono)", fontSize: 12, overflowWrap: "anywhere",
  },
  drop: {
    display: "flex", flexDirection: "column", alignItems: "center", gap: 12, padding: 24, color: "var(--text-secondary)",
    border: "1px dashed var(--border-strong)", borderRadius: "var(--radius-card)", textAlign: "center",
  },
  list: { listStyle: "none", maxHeight: 240, overflowY: "auto", marginTop: 12 },
  row: { display: "flex", gap: 12, padding: "4px 0", fontSize: 13 },
  name: { flex: 1, minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" },
};

let nextId = 1;

/**
 * Web console only: upload music from this browser to a folder of the server. Files
 * dropped anywhere on the page open the window too. One file travels at a time, and
 * the queue goes on with the window closed.
 */
export default function UploadButton({ style }: { style: React.CSSProperties }) {
  const { t } = useTranslation();
  const [shown, setShown] = useState(false);
  const [folder, setFolder] = useState<string | null>(null);
  const [items, setItems] = useState<Item[]>([]);
  const queue = useRef<{ id: number; file: File }[]>([]);
  const busy = useRef(false);
  const input = useRef<HTMLInputElement>(null);

  const update = useCallback((id: number, change: Partial<Item>) => {
    setItems((all) => all.map((item) => (item.id === id ? { ...item, ...change } : item)));
  }, []);

  useEffect(() => {
    // RIARSCast has one folder for each station.
    if (isHosted || !shown || folder !== null) return;
    invoke<{ path: string }[]>("fs_roots").then((roots) => setFolder(roots[0]?.path ?? null)).catch(() => {});
  }, [shown, folder]);

  // Send what is waiting once there is a folder for it.
  const work = useCallback(async () => {
    if (busy.current || (folder === null && !isHosted)) return;
    busy.current = true;
    let added = false;
    for (let next = queue.current.shift(); next; next = queue.current.shift()) {
      const { id, file } = next;
      const ext = file.name.split(".").pop()?.toLowerCase() ?? "";
      if (!EXTENSIONS.includes(ext)) { update(id, { state: "error", text: t("web.upload.rejected") }); continue; }
      const progress = (part: number) => update(id, { state: "sending", text: t("web.upload.sending", { percent: Math.round(part * 100) }) });
      progress(0);
      try {
        const inLibrary = await invoke<boolean | null>("library_upload", { folder, file, progress });
        update(id, { state: "done", text: inLibrary === false ? t("cast.notScanned") : t("web.upload.done") });
        added = true;
      } catch (e) {
        const text = String(e);
        update(id, {
          state: "error",
          text: text.startsWith("Not an audio") ? t("web.upload.not_audio") : text.startsWith("The file is larger") ? t("web.upload.too_large") : text,
        });
      }
    }
    busy.current = false;
    if (added) window.dispatchEvent(new Event("library-changed"));
  }, [folder, t, update]);

  const newest = items[items.length - 1]?.id;
  useEffect(() => { void work(); }, [work, newest]);

  const add = useCallback((files: FileList | null) => {
    const fresh = [...(files ?? [])].map((file) => ({ id: nextId++, file }));
    if (fresh.length === 0) return;
    queue.current.push(...fresh);
    setItems((all) => [...all.filter((item) => item.state !== "done"), ...fresh.map(({ id, file }) => ({ id, name: file.name, state: "waiting" as const }))]);
    setShown(true);
  }, []);

  // Files dropped on the page; without this the browser would leave the console to open them.
  useEffect(() => {
    const isFiles = (e: DragEvent) => e.dataTransfer?.types.includes("Files") ?? false;
    const over = (e: DragEvent) => { if (isFiles(e)) e.preventDefault(); };
    const drop = (e: DragEvent) => {
      if (!isFiles(e)) return;
      e.preventDefault();
      add(e.dataTransfer?.files ?? null);
    };
    window.addEventListener("dragover", over);
    window.addEventListener("drop", drop);
    return () => { window.removeEventListener("dragover", over); window.removeEventListener("drop", drop); };
  }, [add]);

  const chooseFolder = async () => {
    const path = await open({ directory: true });
    if (typeof path === "string") setFolder(path);
  };

  return (
    <>
      <button type="button" style={style} onClick={() => setShown(true)}>{t("web.upload.title")}</button>
      {shown && (
        <Dialog title={t("web.upload.title")} onClose={() => setShown(false)}>
          {!isHosted && <button type="button" style={S.folder} title={t("schedule.chooseFolder")} onClick={() => { void chooseFolder(); }}>
            <Folder size={16} strokeWidth={1.5} aria-hidden /> {folder ?? t("web.noFolders")}
          </button>}
          <div style={S.drop}>
            {t("web.upload.hint")}
            <button type="button" style={S.btn} disabled={folder === null && !isHosted} onClick={() => input.current?.click()}>{t("web.upload.choose")}</button>
            <input ref={input} type="file" hidden multiple accept={EXTENSIONS.map((e) => `.${e}`).join(",")}
              onChange={(e) => { add(e.target.files); e.target.value = ""; }} />
          </div>
          <ul style={S.list}>
            {items.map((item) => (
              <li key={item.id} style={S.row}>
                <span style={S.name} title={item.name}>{item.name}</span>
                <span style={{ color: item.state === "error" ? "var(--red)" : item.state === "done" ? "var(--green)" : "var(--text-secondary)" }}>{item.text ?? "…"}</span>
              </li>
            ))}
          </ul>
        </Dialog>
      )}
    </>
  );
}
