/** Commands that RIARSCast answers itself and not the station (docs/riarscast-console.md):
 *  the user's stations, the remote DJ and the upload, with its quota per station. */
import i18n from "i18next";
import type { Args } from "./commands";
import { csrf, slug } from "./hosted";
import { checked, http } from "./http";
import { folderHeader } from "../../src/web/uploadFiles";

/** `folder` as RIARSCast wants it: inside the station's music, with no more of the disk. */
async function insideMedia(folder: string): Promise<string> {
  const roots = await http.get<{ path: string }[]>("/fs/roots");
  const root = roots.find((r) => folder === r.path || /^[\\/]/.test(folder.slice(r.path.length)) && folder.startsWith(r.path));
  return root ? folder.slice(root.path.length).split(/[\\/]/).filter(Boolean).join("/") : "";
}

async function ask<T>(method: "GET" | "POST" | "PUT" | "DELETE", path: string, body?: BodyInit): Promise<T> {
  const headers: Record<string, string> = method === "GET" ? {} : { "X-CSRF-Token": csrf() };
  const res = await checked(fetch(path, { method, headers, body }));
  const text = await res.text();
  return (text ? JSON.parse(text) : null) as T;
}

/** Whether the station added it to its library. XMLHttpRequest, for the progress. */
function upload(folder: string, file: File, onProgress: (fraction: number) => void): Promise<boolean> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open("POST", `/api/stations/${slug}/upload`);
    xhr.setRequestHeader("X-CSRF-Token", csrf());
    xhr.setRequestHeader("X-File-Name", encodeURIComponent(file.name));
    xhr.setRequestHeader("X-Folder", folderHeader(folder));
    xhr.setRequestHeader("Content-Type", "application/octet-stream");
    xhr.upload.onprogress = (e) => { if (e.lengthComputable) onProgress(e.loaded / e.total); };
    xhr.onload = () => {
      let body: { added_to_library?: boolean; error?: string } = {};
      try { body = JSON.parse(xhr.responseText) as typeof body; } catch { /* not JSON */ }
      if (xhr.status === 201) { resolve(body.added_to_library === true); return; }
      const known: Record<number, string> = {
        400: "web.upload.rejected", 413: "web.upload.too_large", 422: "web.upload.not_audio", 507: "cast.quota",
      };
      const key = known[xhr.status];
      reject(key ? i18n.t(key) : body.error ?? `HTTP ${xhr.status}`);
    };
    xhr.onerror = () => reject(i18n.t("web.lost"));
    xhr.send(file);
  });
}

export const castCommands: Record<string, (args: Args) => Promise<unknown>> = {
  cast_stations: () => ask("GET", "/api/stations"),
  cast_dj: () => ask("GET", `/api/stations/${slug}/dj`),
  cast_dj_login: () => ask("GET", "/api/account/dj"),
  cast_dj_new: () => ask("POST", "/api/account/dj"),
  cast_dj_remove: () => ask("DELETE", "/api/account/dj"),
  cast_page: () => ask("GET", `/listen/${slug}/now`),
  cast_page_save: (args) => ask("PUT", `/api/stations/${slug}/page`, JSON.stringify(args)),
  cast_logo: (args) => ask("PUT", `/api/stations/${slug}/logo`, args.png as Blob),
  cast_logo_remove: () => ask("DELETE", `/api/stations/${slug}/logo`),
  library_upload: async (args) => {
    const folder = [await insideMedia(args.folder as string), args.inside as string].filter(Boolean).join("/");
    return upload(folder, args.file as File, args.progress as (fraction: number) => void);
  },
};
