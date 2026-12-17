/** The events the interface listens to, from the WebSocket (`/ws/events?console=1`). */
import { slug } from "./hosted";
import { getToken, http } from "./http";

type Handler = (payload: unknown) => void;
const handlers = new Map<string, Set<Handler>>();

export function on(event: string, handler: Handler): () => void {
  const set = handlers.get(event) ?? new Set();
  handlers.set(event, set.add(handler));
  return () => { set.delete(handler); };
}

export function emit(event: string, payload: unknown): void {
  for (const handler of [...(handlers.get(event) ?? [])]) handler(payload);
}

/** Emitted with `false` when the connection drops and `true` when it is back. */
export const CONNECTION = "riars-connection";

function receive(text: string): void {
  const message = JSON.parse(text) as { type?: string; revision?: number; levels?: unknown };
  switch (message.type) {
    case undefined: emit("engine-state", message); break;
    case "automation": emit("automation", message); break;
    case "playlist": emit("playlist-revision", message.revision); break;
    case "levels": emit("levels", message.levels); break;
  }
}

let socket: WebSocket | null = null;
let retry: ReturnType<typeof setTimeout> | undefined;
let poll: ReturnType<typeof setInterval> | undefined;

export function connect(): void {
  disconnect();
  const address = new URL(slug ? `/api/stations/${slug}/ws/events` : "/ws/events", location.href);
  address.protocol = location.protocol === "https:" ? "wss:" : "ws:";
  address.search = slug ? "?console=1" : `?console=1&token=${encodeURIComponent(getToken() ?? "")}`;
  const ws = new WebSocket(address);
  socket = ws;
  ws.onopen = () => emit(CONNECTION, true);
  ws.onmessage = (e: MessageEvent<string>) => receive(e.data);
  ws.onclose = () => {
    if (socket !== ws) return;
    emit(CONNECTION, false);
    retry = setTimeout(connect, 3000);
  };
  // The API does not push the stream's state: ask for it while someone is looking.
  let last = "";
  poll = setInterval(() => {
    if (document.hidden || !handlers.get("stream-status")?.size) return;
    http.get("/stream").then((status) => {
      const text = JSON.stringify(status);
      if (text !== last) emit("stream-status", status);
      last = text;
    }).catch(() => { /* the lost connection is already shown */ });
  }, 2000);
}

export function disconnect(): void {
  clearTimeout(retry);
  clearInterval(poll);
  const old = socket;
  socket = null;
  old?.close();
}
