import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { api, csrfToken } from "../api";
import { ACCEPT, canChooseFolder, droppedFiles, folderHeader, FOLDER_INPUT, looseFiles, pickedFolder, type Picked } from "../../../src/web/uploadFiles";
import { UploadQueue, type Answer, type QueueItem, type UploadStatus } from "../../../src/web/uploadQueue";

/** A whole folder can be thousands: first what is being sent and what failed. */
const ORDER = { sending: 0, failed: 1, waiting: 2, done: 3 };
const shownItems = (items: QueueItem<UploadStatus>[]): QueueItem<UploadStatus>[] =>
  items.length <= 20
    ? items
    : [...items].sort((a, b) => ORDER[a.status.kind] - ORDER[b.status.kind] || a.id - b.id).slice(0, 200);

/** One file to the station, with its progress. Resolves with status 0 on a network error. */
function send(slug: string, folder: string, file: File, onProgress: (fraction: number) => void): Promise<Answer> {
  return new Promise((resolve) => {
    const request = new XMLHttpRequest();
    request.open("POST", `/api/stations/${encodeURIComponent(slug)}/upload`);
    request.withCredentials = true;
    request.setRequestHeader("X-CSRF-Token", csrfToken());
    request.setRequestHeader("X-File-Name", encodeURIComponent(file.name));
    request.setRequestHeader("X-Folder", folderHeader(folder));
    request.setRequestHeader("Content-Type", "application/octet-stream");
    request.upload.onprogress = (event) => {
      if (event.lengthComputable) onProgress(event.loaded / event.total);
    };
    request.onload = () => {
      let body: Record<string, unknown> = {};
      try {
        body = JSON.parse(request.responseText) as Record<string, unknown>;
      } catch {
        /* not JSON */
      }
      resolve({ status: request.status, body });
    };
    request.onerror = () => resolve({ status: 0, body: {} });
    request.send(file);
  });
}

const queues = new Map<string, UploadQueue>();
const folderListeners = new Map<string, Set<() => void>>();

function foldersChanged(slug: string): void {
  for (const listener of folderListeners.get(slug) ?? []) listener();
}

function queueFor(slug: string): UploadQueue {
  let queue = queues.get(slug);
  if (!queue) {
    queue = new UploadQueue(
      (job, onProgress) => send(slug, job.folder, job.file, onProgress),
      () => foldersChanged(slug),
    );
    queues.set(slug, queue);
  }
  return queue;
}

/** The next to sign in on this page does not see, nor send, what this user added. */
export function dropUploads(): void {
  for (const queue of queues.values()) queue.drop();
  queues.clear();
}

export default function Upload({ slug }: { slug: string }) {
  const { t } = useTranslation();
  const queue = queueFor(slug);
  const items = useSyncExternalStore(queue.subscribe, queue.getSnapshot);
  const [over, setOver] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const folderInput = useRef<HTMLInputElement>(null);

  // The folders at the top of the station's music; the console goes deeper.
  const [folders, setFolders] = useState<string[]>([]);
  const [into, setInto] = useState("");
  const readFolders = useCallback(() => {
    const station = `/api/stations/${encodeURIComponent(slug)}/v1/fs`;
    api<{ path: string }[]>("GET", `${station}/roots`)
      .then((roots) => api<{ dirs: { name: string }[] }>("GET", `${station}/list?path=${encodeURIComponent(roots?.[0]?.path ?? "")}`))
      .then((listing) => setFolders(listing?.dirs.map((dir) => dir.name) ?? []))
      .catch(() => undefined);
  }, [slug]);
  useEffect(readFolders, [readFolders]);
  useEffect(() => {
    const listeners = folderListeners.get(slug) ?? new Set<() => void>();
    listeners.add(readFolders);
    folderListeners.set(slug, listeners);
    return () => {
      listeners.delete(readFolders);
      if (listeners.size === 0) folderListeners.delete(slug);
    };
  }, [slug, readFolders]);

  const failure = (answer: Answer): string => {
    switch (answer.status) {
      case 400:
        return t("upload.rejected");
      case 409:
        return answer.body.error === "The station is not running" ? t("station.not_running") : t("login.busy");
      case 413:
        return t("upload.too_large");
      case 422:
        return t("upload.not_audio");
      case 503:
        return t("login.busy");
      case 507:
        return t("upload.quota");
      default:
        return t("common.error");
    }
  };

  const add = ({ files, empty }: Picked) => {
    if (files.length + empty.length === 0) return;
    queue.reject(empty, t("upload.no_audio"));
    queue.add(files.map(({ file, folder }) => ({
      folder: [into, folder].filter(Boolean).join("/"),
      file,
    })));
  };

  const label = (status: UploadStatus): string => {
    switch (status.kind) {
      case "waiting":
        return "";
      case "sending":
        return t("upload.sending", { percent: status.percent });
      case "done":
        return status.answer.body.added_to_library === true ? t("upload.done") : t("upload.not_scanned");
      case "failed":
        return status.message ?? failure(status.answer);
    }
  };

  return (
    <>
      <h2 className="section-title">{t("upload.title")}</h2>
      {folders.length > 0 && (
        <label className="field upload-into">
          <span>{t("upload.destination")}</span>
          <select value={into} onChange={(event) => setInto(event.target.value)}>
            <option value="">/</option>
            {folders.map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </select>
        </label>
      )}
      <div
        className={`card upload-drop${over ? " upload-over" : ""}`}
        onDragOver={(event) => {
          event.preventDefault();
          setOver(true);
        }}
        onDragLeave={() => setOver(false)}
        onDrop={(event) => {
          event.preventDefault();
          setOver(false);
          void droppedFiles(event.dataTransfer).then(add);
        }}
      >
        <p className="muted">{t("upload.hint")}</p>
        <button type="button" className="btn" onClick={() => input.current?.click()}>
          {t("upload.choose")}
        </button>
        {canChooseFolder && (
          <button type="button" className="btn" onClick={() => folderInput.current?.click()}>
            {t("upload.folder")}
          </button>
        )}
        <input
          ref={input}
          type="file"
          multiple
          accept={ACCEPT}
          hidden
          onChange={(event) => {
            add(looseFiles(event.target.files));
            event.target.value = "";
          }}
        />
        <input
          ref={folderInput}
          type="file"
          {...FOLDER_INPUT}
          hidden
          onChange={(event) => {
            add(pickedFolder(event.target.files));
            event.target.value = "";
          }}
        />
      </div>
      {items.length > 1 && (
        <p className="muted" role="status">
          {items.filter((item) => item.status.kind === "done").length} / {items.length}
        </p>
      )}
      {items.length > 0 && (
        <ul className="playlist upload-list">
          {shownItems(items).map((item) => (
            <li className="playlist-item" key={item.id}>
              <span className="playlist-name">
                {item.name}
              </span>
              <span className={item.status.kind === "failed" ? "warn" : "playlist-time"}>{label(item.status)}</span>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}
