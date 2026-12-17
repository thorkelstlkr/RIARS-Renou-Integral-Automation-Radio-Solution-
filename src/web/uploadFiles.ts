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

export interface PickedFile {
  file: File;
  /** The folders it came in, such as `Jingles/Night`; empty for a loose file. */
  folder: string;
}

export interface Picked {
  files: PickedFile[];
  /** Folders with no audio inside, by name. */
  empty: string[];
}

/** Covers, texts and the hidden files of macOS (`._song.mp3`) come along with the music. */
const isMusic = (name: string): boolean => isAudio(name) && !name.startsWith(".");

export const looseFiles = (list: FileList | null): Picked =>
  ({ files: Array.from(list ?? []).map((file) => ({ file, folder: "" })), empty: [] });

/** From an `<input webkitdirectory>`: every file of the folder and of those inside it. */
export function pickedFolder(list: FileList | null): Picked {
  const all = Array.from(list ?? []);
  const files = all
    .filter((f) => isMusic(f.name))
    .sort((a, b) => a.webkitRelativePath.localeCompare(b.webkitRelativePath, undefined, { numeric: true }))
    .map((file) => ({ file, folder: file.webkitRelativePath.split("/").slice(0, -1).join("/") }));
  const name = all[0]?.webkitRelativePath.split("/")[0];
  return { files, empty: name && files.length === 0 ? [name] : [] };
}

/** Files and folders dropped. Call it inside the event: the browser empties `data` after it. */
export async function droppedFiles(data: DataTransfer | null): Promise<Picked> {
  const loose = Array.from(data?.files ?? []);
  const entries = Array.from(data?.items ?? []).map((item) => (item.kind === "file" ? item.webkitGetAsEntry?.() ?? null : null));
  const folders = entries.filter((e): e is FileSystemDirectoryEntry => e?.isDirectory === true);
  if (folders.length === 0) return looseFiles(data?.files ?? null);
  // A folder is also in `files`, as a file that cannot be read.
  const names = new Set(folders.map((f) => f.name));
  const picked: Picked = { files: loose.filter((f) => !names.has(f.name)).map((file) => ({ file, folder: "" })), empty: [] };
  for (const folder of folders) {
    const found = await walk(folder, folder.name);
    if (found.length === 0) picked.empty.push(folder.name);
    picked.files.push(...found);
  }
  return picked;
}

async function walk(folder: FileSystemDirectoryEntry, path: string): Promise<PickedFile[]> {
  const reader = folder.createReader();
  const inside: FileSystemEntry[] = [];
  // Each call gives up to 100; the last one, none.
  for (;;) {
    const some = await new Promise<FileSystemEntry[]>((resolve) => reader.readEntries(resolve, () => resolve([])));
    if (some.length === 0) break;
    inside.push(...some);
  }
  inside.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }));
  const files: PickedFile[] = [];
  for (const entry of inside) {
    if (entry.isDirectory) files.push(...(await walk(entry as FileSystemDirectoryEntry, `${path}/${entry.name}`)));
    else if (isMusic(entry.name)) {
      const file = await new Promise<File | null>((resolve) => (entry as FileSystemFileEntry).file(resolve, () => resolve(null)));
      if (file) files.push({ file, folder: path });
    }
  }
  return files;
}

/** The header with the folder inside the destination. macOS writes accents apart: joined,
 *  they are the same folder as one made from here. */
export const folderHeader = (folder: string): string => encodeURIComponent(folder.normalize("NFC"));

/** Closing the page would leave a folder half uploaded: the browser asks first. */
export function askBeforeLeaving(event: BeforeUnloadEvent): void {
  event.preventDefault();
}
