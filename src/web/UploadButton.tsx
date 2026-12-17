import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { Folder } from "lucide-react";
import Dialog from "../menu/Dialog";
import { ACCEPT, askBeforeLeaving, canChooseFolder, droppedFiles, FOLDER_INPUT, isAudio, looseFiles, pickedFolder, type Picked } from "./uploadFiles";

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
  label: { marginBottom: 4, fontSize: 12, color: "var(--text-secondary)" },
  buttons: { display: "flex", flexWrap: "wrap", justifyContent: "center", gap: 8 },
  count: { marginTop: 12, fontFamily: "var(--font-mono)", fontSize: 13, color: "var(--text-secondary)" },
  list: { listStyle: "none", maxHeight: 240, overflowY: "auto", marginTop: 12 },
  row: { display: "flex", gap: 12, padding: "4px 0", fontSize: 13 },
  name: { flex: 1, minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" },
};

let nextId = 1;

/** A whole folder can be thousands: first what is being sent and what failed. */
const ORDER = { sending: 0, error: 1, waiting: 2, done: 3 };
const shownItems = (items: Item[]): Item[] =>
  items.length <= 20 ? items : [...items].sort((a, b) => ORDER[a.state] - ORDER[b.state] || a.id - b.id).slice(0, 200);

interface Queued {
  id: number;
  file: File;
  /** The folders it came in. */
  inside: string;
  /** The destination chosen when it was added. */
  to: string | null;
}

/**
 * Web console only: upload music from this browser to a folder of the server. Files
 * dropped anywhere on the page open the window too. One file travels at a time, and
 * the queue goes on with the window closed.
 */
export default function UploadButton({ style }: { style: React.CSSProperties }) {
  const { t } = useTranslation();
  const [shown, setShown] = useState(false);
  const [folder, setFolder] = useState<string | null>(null);
  // For `add`, which outlives a render.
  const destination = useRef(folder);
  destination.current = folder;
  const [items, setItems] = useState<Item[]>([]);
  const queue = useRef<Queued[]>([]);
  const busy = useRef(false);
  const input = useRef<HTMLInputElement>(null);
  const folderInput = useRef<HTMLInputElement>(null);

  const update = useCallback((id: number, change: Partial<Item>) => {
    setItems((all) => all.map((item) => (item.id === id ? { ...item, ...change } : item)));
  }, []);

  useEffect(() => {
    if (!shown || folder !== null) return;
    invoke<{ path: string }[]>("fs_roots").then((roots) => setFolder(roots[0]?.path ?? null)).catch(() => {});
  }, [shown, folder]);

  // Send what is waiting once there is a folder for it.
  const work = useCallback(async () => {
    if (busy.current || folder === null) return;
    busy.current = true;
    window.addEventListener("beforeunload", askBeforeLeaving);
    let added = false;
    for (let next = queue.current.shift(); next; next = queue.current.shift()) {
      const { id, file, inside, to } = next;
      if (!isAudio(file.name)) { update(id, { state: "error", text: t("web.upload.rejected") }); continue; }
      const progress = (part: number) => update(id, { state: "sending", text: t("web.upload.sending", { percent: Math.round(part * 100) }) });
      progress(0);
      try {
        const inLibrary = await invoke<boolean | null>("library_upload", { folder: to ?? folder, inside, file, progress });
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
    window.removeEventListener("beforeunload", askBeforeLeaving);
    if (added) window.dispatchEvent(new Event("library-changed"));
  }, [folder, t, update]);

  const newest = items[items.length - 1]?.id;
  useEffect(() => { void work(); }, [work, newest]);

  const add = useCallback(({ files, empty }: Picked) => {
    const fresh = files.map(({ file, folder: inside }) => ({ id: nextId++, file, inside, to: destination.current }));
    const none = empty.map((name) => ({ id: nextId++, name, state: "error" as const, text: t("web.upload.no_audio") }));
    if (fresh.length + none.length === 0) return;
    // Those already uploaded leave the list once there is nothing else to count them with.
    const going = busy.current;
    queue.current.push(...fresh);
    setItems((all) => [...(going ? all : all.filter((item) => item.state !== "done")), ...none,
      ...fresh.map(({ id, file, inside }) => ({ id, name: inside ? `${inside}/${file.name}` : file.name, state: "waiting" as const }))]);
    setShown(true);
  }, [t]);

  // Files dropped on the page; without this the browser would leave the console to open them.
  useEffect(() => {
    const isFiles = (e: DragEvent) => e.dataTransfer?.types.includes("Files") ?? false;
    const over = (e: DragEvent) => { if (isFiles(e)) e.preventDefault(); };
    const drop = (e: DragEvent) => {
      if (!isFiles(e)) return;
      e.preventDefault();
      void droppedFiles(e.dataTransfer).then(add);
    };
    window.addEventListener("dragover", over);
    window.addEventListener("drop", drop);
    return () => { window.removeEventListener("dragover", over); window.removeEventListener("drop", drop); };
  }, [add]);

  const chooseFolder = async () => {
    const path = await open({ directory: true, defaultPath: folder ?? undefined });
    if (typeof path === "string") setFolder(path);
  };

  const done = items.filter((item) => item.state === "done").length;

  return (
    <>
      <button type="button" style={style} onClick={() => setShown(true)}>{t("web.upload.title")}</button>
      {shown && (
        <Dialog title={t("web.upload.title")} onClose={() => setShown(false)}>
          <div style={S.label}>{t("web.upload.destination")}</div>
          <button type="button" style={S.folder} title={t("schedule.chooseFolder")} onClick={() => { void chooseFolder(); }}>
            <Folder size={16} strokeWidth={1.5} style={{ flexShrink: 0 }} aria-hidden /> {folder ?? t("web.noFolders")}
          </button>
          <div style={S.drop}>
            {t("web.upload.hint")}
            <div style={S.buttons}>
              <button type="button" style={S.btn} disabled={folder === null} onClick={() => input.current?.click()}>{t("web.upload.choose")}</button>
              {canChooseFolder && <button type="button" style={S.btn} disabled={folder === null} onClick={() => folderInput.current?.click()}>{t("web.upload.folder")}</button>}
            </div>
            <input ref={input} type="file" hidden multiple accept={ACCEPT}
              onChange={(e) => { add(looseFiles(e.target.files)); e.target.value = ""; }} />
            <input ref={folderInput} type="file" hidden {...FOLDER_INPUT}
              onChange={(e) => { add(pickedFolder(e.target.files)); e.target.value = ""; }} />
          </div>
          {items.length > 1 && <p style={S.count} role="status">{done} / {items.length}</p>}
          <ul style={S.list}>
            {shownItems(items).map((item) => (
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
