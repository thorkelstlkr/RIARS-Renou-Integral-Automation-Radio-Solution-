/** What the page and the worker of a DJ who is live from the browser tell each other. */
export type ToWorker =
  | { type: "start"; url: string; rate: number; title: string; port: MessagePort }
  | { type: "title"; title: string }
  | { type: "stop" };

export type FromWorker = { state: "live" | "reconnecting" } | { state: "ended"; why: string };
