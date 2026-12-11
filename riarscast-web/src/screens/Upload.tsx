import { useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { csrfToken } from "../api";

// The station's library formats (docs/riarscast-1g.md).
const ACCEPT = ".mp3,.flac,.wav,.ogg,.aac,.m4a";

type Status =
  | { kind: "waiting" }
  | { kind: "sending"; percent: number }
  | { kind: "done"; name: string; added: boolean }
  | { kind: "failed"; message: string };

interface Item {
  id: number;
  file: File;
  status: Status;
}

interface Answer {
  status: number;
  body: { name?: string; added_to_library?: boolean; error?: string };
}

/** One file to the station, with its progress. Resolves with status 0 on a network error. */
function send(slug: string, file: File, onProgress: (percent: number) => void): Promise<Answer> {
  return new Promise((resolve) => {
    const request = new XMLHttpRequest();
    request.open("POST", `/api/stations/${encodeURIComponent(slug)}/upload`);
    request.withCredentials = true;
    request.setRequestHeader("X-CSRF-Token", csrfToken());
    request.setRequestHeader("X-File-Name", encodeURIComponent(file.name));
    request.setRequestHeader("Content-Type", "application/octet-stream");
    request.upload.onprogress = (event) => {
      if (event.lengthComputable) onProgress(Math.round((event.loaded / event.total) * 100));
    };
    request.onload = () => {
      let body: Answer["body"] = {};
      try {
        body = JSON.parse(request.responseText) as Answer["body"];
      } catch {
        /* not JSON */
      }
      resolve({ status: request.status, body });
    };
    request.onerror = () => resolve({ status: 0, body: {} });
    request.send(file);
  });
}

export default function Upload({ slug }: { slug: string }) {
  const { t } = useTranslation();
  const [items, setItems] = useState<Item[]>([]);
  const [over, setOver] = useState(false);
  const running = useRef(false);
  const queue = useRef<Item[]>([]);
  const nextId = useRef(1);
  const input = useRef<HTMLInputElement>(null);

  const update = (id: number, status: Status) =>
    setItems((list) => list.map((item) => (item.id === id ? { ...item, status } : item)));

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

  const work = async () => {
    if (running.current) return;
    running.current = true;
    while (queue.current.length > 0) {
      const item = queue.current.shift()!;
      update(item.id, { kind: "sending", percent: 0 });
      const answer = await send(slug, item.file, (percent) => update(item.id, { kind: "sending", percent }));
      if (answer.status === 201 && answer.body.name) {
        update(item.id, { kind: "done", name: answer.body.name, added: answer.body.added_to_library === true });
      } else {
        update(item.id, { kind: "failed", message: failure(answer) });
      }
    }
    running.current = false;
  };

  const add = (files: FileList | null) => {
    if (!files || files.length === 0) return;
    const added = Array.from(files).map((file) => ({ id: nextId.current++, file, status: { kind: "waiting" } as Status }));
    queue.current.push(...added);
    setItems((list) => [...list, ...added]);
    void work();
  };

  const label = (status: Status): string => {
    switch (status.kind) {
      case "waiting":
        return "";
      case "sending":
        return t("upload.sending", { percent: status.percent });
      case "done":
        return status.added ? t("upload.done") : t("upload.not_scanned");
      case "failed":
        return status.message;
    }
  };

  return (
    <>
      <h2 className="section-title">{t("upload.title")}</h2>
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
          add(event.dataTransfer.files);
        }}
      >
        <p className="muted">{t("upload.hint")}</p>
        <button type="button" className="btn" onClick={() => input.current?.click()}>
          {t("upload.choose")}
        </button>
        <input
          ref={input}
          type="file"
          multiple
          accept={ACCEPT}
          hidden
          onChange={(event) => {
            add(event.target.files);
            event.target.value = "";
          }}
        />
      </div>
      {items.length > 0 && (
        <ul className="playlist upload-list">
          {items.map((item) => (
            <li className="playlist-item" key={item.id}>
              <span className="playlist-name">
                {item.status.kind === "done" ? item.status.name : item.file.name}
              </span>
              <span className={item.status.kind === "failed" ? "warn" : "playlist-time"}>{label(item.status)}</span>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}
