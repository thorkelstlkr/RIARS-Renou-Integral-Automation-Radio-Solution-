/** The upload queue of the web console and of RIARSCast's panel. It lives outside React: a
 *  screen that closes or is mounted again does not lose it, and a refusal that passes (another
 *  upload, a station that restarts, no network) waits instead of failing. */
import { askBeforeLeaving } from "./uploadFiles";

export interface QueueItem<S> {
  id: number;
  name: string;
  status: S;
}

export interface Answer {
  status: number;
  body: Record<string, unknown>;
}

export type Verdict = "done" | "failed" | "retry" | "stop";

export function verdict(status: number): Verdict {
  if (status >= 200 && status < 300) return "done";
  if (status === 0 || status === 409 || status === 429 || status === 503) return "retry";
  if (status === 401) return "stop";
  return "failed";
}

export type UploadStatus =
  | { kind: "waiting" }
  | { kind: "sending"; percent: number }
  | { kind: "done"; answer: Answer }
  | { kind: "failed"; answer: Answer; message?: string };

export interface NewJob<F = string> {
  folder: F;
  file: File;
  name?: string;
}

export interface Job<F = string> {
  id: number;
  folder: F;
  file: File;
}

const RETRY_START = 5_000;
const RETRY_MIDDLE = 10_000;
const RETRY_LATER = 20_000;
const RETRY_LIMIT = 10 * 60_000;

let guarded = 0;

function sameStatus(a: UploadStatus, b: UploadStatus): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === "waiting") return true;
  if (a.kind === "sending" && b.kind === "sending") return a.percent === b.percent;
  if (a.kind === "done" && b.kind === "done") return a.answer === b.answer;
  if (a.kind === "failed" && b.kind === "failed") return a.answer === b.answer && a.message === b.message;
  return false;
}

export class UploadQueue<F = string> {
  private readonly send: (job: Job<F>, onProgress: (fraction: number) => void) => Promise<Answer>;
  private readonly onFinished?: () => void;
  private readonly items: QueueItem<UploadStatus>[] = [];
  private readonly jobs: Job<F>[] = [];
  private readonly listeners = new Set<() => void>();
  private snapshot: QueueItem<UploadStatus>[] = [];
  private nextId = 1;
  private running = false;
  private guardedHere = false;
  private retries = 0;
  private retrySince: number | null = null;
  private lastAnswer: Answer | null = null;
  private uploaded = false;

  constructor(
    send: (job: Job<F>, onProgress: (fraction: number) => void) => Promise<Answer>,
    onFinished?: () => void,
  ) {
    this.send = send;
    this.onFinished = onFinished;
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  getSnapshot = (): QueueItem<UploadStatus>[] => this.snapshot;

  add(files: NewJob<F>[]): void {
    if (files.length === 0) return;
    if (this.jobs.length === 0) this.setGuard(true);
    for (const { folder, file, name } of files) {
      const id = this.nextId++;
      const shown = name ?? (typeof folder === "string" && folder ? `${folder}/${file.name}` : file.name);
      this.items.push({ id, name: shown, status: { kind: "waiting" } });
      this.jobs.push({ id, folder, file });
    }
    this.publish();
    if (!this.running) void this.run();
  }

  reject(names: string[], message?: string): void {
    if (names.length === 0) return;
    for (const name of names) {
      const id = this.nextId++;
      this.items.push({
        id,
        name,
        status: {
          kind: "failed",
          answer: { status: 0, body: message ? { error: message } : {} },
          message,
        },
      });
    }
    this.publish();
  }

  clearFinished(): void {
    this.remove((kind) => kind === "done" || kind === "failed");
  }

  clearDone(): void {
    this.remove((kind) => kind === "done");
  }

  /** Forget everything: whoever added it signed out. */
  drop(): void {
    this.jobs.length = 0;
    this.items.length = 0;
    this.setGuard(false);
    this.publish();
  }

  private remove(match: (kind: UploadStatus["kind"]) => boolean): void {
    let changed = false;
    for (let i = this.items.length - 1; i >= 0; i -= 1) {
      if (match(this.items[i].status.kind)) {
        this.items.splice(i, 1);
        changed = true;
      }
    }
    if (changed) this.publish();
  }

  private publish(): void {
    this.snapshot = this.items.slice();
    for (const listener of this.listeners) listener();
  }

  private setStatus(id: number, status: UploadStatus): void {
    const index = this.items.findIndex((item) => item.id === id);
    if (index < 0) return;
    const current = this.items[index];
    if (sameStatus(current.status, status)) return;
    this.items[index] = { ...current, status };
    this.publish();
  }

  private setGuard(on: boolean): void {
    if (this.guardedHere === on) return;
    this.guardedHere = on;
    guarded += on ? 1 : -1;
    if (typeof window === "undefined") return;
    if (on && guarded === 1) window.addEventListener("beforeunload", askBeforeLeaving);
    if (!on && guarded === 0) window.removeEventListener("beforeunload", askBeforeLeaving);
  }

  private progress(id: number, fraction: number): void {
    const index = this.items.findIndex((item) => item.id === id);
    if (index < 0 || this.items[index].status.kind !== "sending") return;
    const percent = Math.max(0, Math.min(100, Math.round(fraction <= 1 ? fraction * 100 : fraction)));
    this.setStatus(id, { kind: "sending", percent });
  }

  private resetRetry(): void {
    this.retries = 0;
    this.retrySince = null;
    this.lastAnswer = null;
  }

  private finishRetryFailure(id: number, answer: Answer): void {
    this.setStatus(id, { kind: "failed", answer });
    this.jobs.shift();
    this.resetRetry();
    if (this.jobs.length === 0) this.setGuard(false);
  }

  private failRemaining(answer: Answer): void {
    const ids = new Set(this.jobs.map((job) => job.id));
    this.jobs.length = 0;
    let changed = false;
    for (let i = 0; i < this.items.length; i += 1) {
      const current = this.items[i];
      if (!ids.has(current.id)) continue;
      const status: UploadStatus = { kind: "failed", answer };
      if (!sameStatus(current.status, status)) {
        this.items[i] = { ...current, status };
        changed = true;
      }
    }
    this.resetRetry();
    this.setGuard(false);
    if (changed) this.publish();
  }

  private async run(): Promise<void> {
    this.running = true;
    try {
      while (this.jobs.length > 0) {
        const job = this.jobs[0];
        this.setStatus(job.id, { kind: "sending", percent: 0 });
        let answer: Answer;
        try {
          answer = await this.send(
            { id: job.id, folder: job.folder, file: job.file },
            (fraction) => this.progress(job.id, fraction),
          );
        } catch (error) {
          answer = { status: 0, body: { error: String(error) } };
        }
        if (!answer || typeof answer.status !== "number") {
          answer = { status: 0, body: { error: String(answer) } };
        }
        const kind = verdict(answer.status);
        if (kind === "done") {
          this.setStatus(job.id, { kind: "done", answer });
          this.jobs.shift();
          this.resetRetry();
          this.uploaded = true;
          if (this.jobs.length === 0) this.setGuard(false);
        } else if (kind === "failed") {
          this.setStatus(job.id, { kind: "failed", answer });
          this.jobs.shift();
          this.resetRetry();
          if (this.jobs.length === 0) this.setGuard(false);
        } else if (kind === "stop") {
          this.failRemaining(answer);
          break;
        } else {
          const now = Date.now();
          if (this.retrySince === null) this.retrySince = now;
          this.lastAnswer = answer;
          const elapsed = now - this.retrySince;
          if (elapsed >= RETRY_LIMIT) {
            this.finishRetryFailure(job.id, answer);
            continue;
          }
          this.retries += 1;
          const delay = this.retries === 1 ? RETRY_START : this.retries === 2 ? RETRY_MIDDLE : RETRY_LATER;
          this.setStatus(job.id, { kind: "waiting" });
          const wait = Math.min(delay, RETRY_LIMIT - elapsed);
          await new Promise<void>((resolve) => setTimeout(resolve, wait));
          if (Date.now() - (this.retrySince ?? now) >= RETRY_LIMIT) {
            this.finishRetryFailure(job.id, this.lastAnswer ?? answer);
            continue;
          }
        }
      }
    } finally {
      this.running = false;
      if (this.jobs.length === 0) this.setGuard(false);
      if (this.uploaded) {
        this.uploaded = false;
        try {
          this.onFinished?.();
        } catch {
          /* listeners cannot break the queue */
        }
      }
    }
  }
}
