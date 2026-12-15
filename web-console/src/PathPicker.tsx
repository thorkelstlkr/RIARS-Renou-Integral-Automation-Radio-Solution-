import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronUp, FileAudio, Folder } from "lucide-react";
import Dialog from "../../src/menu/Dialog";
import { http } from "./http";

interface Entry { name: string; path: string }
interface Listing { path: string; parent: string | null; dirs: Entry[]; files: Entry[] }

const S: Record<string, React.CSSProperties> = {
  path: { fontFamily: "var(--font-mono)", fontSize: 12, color: "var(--text-secondary)", marginBottom: 8, minHeight: 18, overflowWrap: "anywhere" },
  list: { height: 320, overflowY: "auto", border: "1px solid var(--border)", borderRadius: "var(--radius)", background: "var(--bg-input)" },
  row: { display: "flex", alignItems: "center", gap: 8, width: "100%", padding: "6px 12px", fontSize: 13, textAlign: "start" },
  info: { padding: 16, color: "var(--text-muted)", fontSize: 13 },
  buttons: { display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 16 },
  btn: { padding: "6px 16px", borderRadius: "var(--radius)", background: "var(--bg-panel)", fontSize: 13 },
  primary: { background: "var(--primary)", color: "var(--on-primary)" },
};

/** Choose a folder or an audio file on the server, among the ones it allows. */
export default function PathPicker({ directory, onDone }: { directory: boolean; onDone: (path: string | null) => void }) {
  const { t } = useTranslation();
  const [roots, setRoots] = useState<Entry[] | null>(null);
  const [listing, setListing] = useState<Listing | null>(null);
  const [file, setFile] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const go = useCallback((path: string | null) => {
    setFile(null);
    setError(null);
    if (path === null) { setListing(null); return; }
    http.get<Listing>("/fs/list", { path }).then(setListing).catch((e) => setError(String(e)));
  }, []);

  useEffect(() => {
    http.get<Entry[]>("/fs/roots").then((found) => {
      setRoots(found);
      if (found.length === 1) go(found[0].path);
    }).catch((e) => setError(String(e)));
  }, [go]);

  const chosen = directory ? listing?.path ?? null : file;
  const dirs = listing ? listing.dirs : roots ?? [];
  const files = listing && !directory ? listing.files : [];

  return (
    <Dialog title={t(directory ? "schedule.chooseFolder" : "schedule.chooseFile").replace("…", "")} onClose={() => onDone(null)}>
      <div style={S.path}>{listing?.path}</div>
      <div style={S.list}>
        {listing && (listing.parent !== null || (roots?.length ?? 0) > 1) && (
          <button type="button" style={S.row} onClick={() => go(listing.parent)}>
            <ChevronUp size={16} strokeWidth={1.5} aria-hidden /> ..
          </button>
        )}
        {dirs.map((dir) => (
          <button type="button" key={dir.path} style={S.row} onClick={() => go(dir.path)}>
            <Folder size={16} strokeWidth={1.5} aria-hidden /> {dir.name}
          </button>
        ))}
        {files.map((entry) => (
          <button type="button" key={entry.path} aria-pressed={file === entry.path}
            style={{ ...S.row, background: file === entry.path ? "var(--selected)" : "transparent" }}
            onClick={() => setFile(entry.path)} onDoubleClick={() => onDone(entry.path)}>
            <FileAudio size={16} strokeWidth={1.5} aria-hidden /> {entry.name}
          </button>
        ))}
        {error && <div style={{ ...S.info, color: "var(--red)" }}>{error}</div>}
        {!error && roots?.length === 0 && <div style={S.info}>{t("web.noFolders")}</div>}
        {!error && listing && !directory && files.length === 0 && <div style={S.info}>{t("library.folders.empty")}</div>}
      </div>
      <div style={S.buttons}>
        <button type="button" style={S.btn} onClick={() => onDone(null)}>{t("library.folders.cancel")}</button>
        <button type="button" disabled={!chosen} style={{ ...S.btn, ...S.primary, opacity: chosen ? 1 : 0.5 }}
          onClick={() => onDone(chosen)}>{t(directory ? "schedule.chooseFolder" : "schedule.chooseFile").replace("…", "")}</button>
      </div>
    </Dialog>
  );
}
