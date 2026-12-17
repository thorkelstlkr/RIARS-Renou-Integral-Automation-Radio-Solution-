/** What the two upload screens share: the web console's (UploadButton) and RIARSCast's
 *  simple view. Folders are walked here; the server gets one file at a time, as always. */

/** The library's formats. The server checks again, and opens the file. */
export const AUDIO = ["mp3", "flac", "wav", "ogg", "aac", "m4a"];
export const ACCEPT = AUDIO.map((e) => `.${e}`).join(",");

export const isAudio = (name: string): boolean => AUDIO.includes(name.split(".").pop()?.toLowerCase() ?? "");

/** Phones have no window to choose a folder. */
export const canChooseFolder = "webkitdirectory" in HTMLInputElement.prototype && !/Android|iPhone|iPad/.test(navigator.userAgent);

/** What makes an input choose a folder; React types do not know it. */
export const FOLDER_INPUT = { webkitdirectory: "" };

export interface Picked {
  files: File[];
  /** Folders with no audio inside, by name. */
  empty: string[];
}

/** Covers, texts and the hidden files of macOS (`._song.mp3`) come along with the music. */
const fromFolder = (files: File[]): File[] =>
  files.filter((f) => isAudio(f.name) && !f.name.startsWith("."));

/** From an `<input webkitdirectory>`: every file of the folder and of those inside it. */
export function pickedFolder(list: FileList | null): Picked {
  const all = Array.from(list ?? []);
  const files = fromFolder(all).sort((a, b) => a.webkitRelativePath.localeCompare(b.webkitRelativePath, undefined, { numeric: true }));
  const name = all[0]?.webkitRelativePath.split("/")[0];
  return { files, empty: name && files.length === 0 ? [name] : [] };
}

/** Files and folders dropped. Call it inside the event: the browser empties `data` after it. */
export async function droppedFiles(data: DataTransfer | null): Promise<Picked> {
  const loose = Array.from(data?.files ?? []);
  const entries = Array.from(data?.items ?? []).map((item) => (item.kind === "file" ? item.webkitGetAsEntry?.() ?? null : null));
  const folders = entries.filter((e): e is FileSystemDirectoryEntry => e?.isDirectory === true);
  if (folders.length === 0) return { files: loose, empty: [] };
  // A folder is also in `files`, as a file that cannot be read.
  const names = new Set(folders.map((f) => f.name));
  const picked: Picked = { files: loose.filter((f) => !names.has(f.name)), empty: [] };
  for (const folder of folders) {
    const found = fromFolder(await walk(folder));
    if (found.length === 0) picked.empty.push(folder.name);
    picked.files.push(...found);
  }
  return picked;
}

async function walk(folder: FileSystemDirectoryEntry): Promise<File[]> {
  const reader = folder.createReader();
  const inside: FileSystemEntry[] = [];
  // Each call gives up to 100; the last one, none.
  for (;;) {
    const some = await new Promise<FileSystemEntry[]>((resolve) => reader.readEntries(resolve, () => resolve([])));
    if (some.length === 0) break;
    inside.push(...some);
  }
  inside.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
  const files: File[] = [];
  for (const entry of inside) {
    if (entry.isDirectory) files.push(...(await walk(entry as FileSystemDirectoryEntry)));
    else {
      const file = await new Promise<File | null>((resolve) => (entry as FileSystemFileEntry).file(resolve, () => resolve(null)));
      if (file) files.push(file);
    }
  }
  return files;
}

/** Closing the page would leave a folder half uploaded: the browser asks first. */
export function askBeforeLeaving(event: BeforeUnloadEvent): void {
  event.preventDefault();
}
