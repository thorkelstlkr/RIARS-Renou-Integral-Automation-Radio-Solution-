/// The way out of a DJ who is live from the browser (docs/riarscast-4d.md): MP3 from the
/// sound of the mixer, and the WebSocket to the server. Apart from the page, so a busy page
/// does not cut the programme.

import { createEncoder } from "wasm-media-encoders/esnext";
import type { FromWorker, ToWorker } from "../src/webdjTypes";

/** The encoder (LAME) in base64, put here by `vite.config.ts`. */
declare const __MP3_WASM__: string;

const BITRATE = 192;
/** More than this waiting to go out (some 10 s) is a connection that cannot keep up. */
const MAX_WAITING = (BITRATE * 1000 / 8) * 10;
const RETRY = 2000;
const GIVE_UP = 5 * 60 * 1000;
/** Why the server ends a programme, when trying again makes no sense. */
const FINAL = new Set(["permission", "times", "silent", "error", "stopped", "replaced"]);

/** From bytes: as an address, the browser would ask the network for what is already here. */
function loadEncoder() {
  const bytes = Uint8Array.from(atob(__MP3_WASM__), (char) => char.charCodeAt(0));
  return createEncoder("audio/mpeg", bytes);
}

const tell = (message: FromWorker) => self.postMessage(message);

let socket: WebSocket | null = null;
let encoder: Awaited<ReturnType<typeof loadEncoder>> | null = null;
let url = "";
let rate = 48000;
let title = "";
let live = false;
let over = false;
/** When the connection was lost; 0 with none lost. */
let lostAt = 0;
let wasLive = false;

function end(why: string): void {
  if (over) return;
  over = true;
  live = false;
  socket?.close();
  tell({ state: "ended", why });
}

/** From the first frame again: what comes first after connecting must be the start of one. */
function restart(): void {
  encoder?.configure({ channels: 2, sampleRate: rate, bitrate: BITRATE, outputSampleRate: rate === 48000 ? 48000 : 44100 });
}

function lost(): void {
  if (over) return;
  live = false;
  // Never been live: the first try failed, and the DJ is looking.
  if (!wasLive) return end("error");
  const now = Date.now();
  lostAt ||= now;
  if (now - lostAt > GIVE_UP) return end("error");
  tell({ state: "reconnecting" });
  setTimeout(connect, RETRY);
}

function connect(): void {
  if (over) return;
  const mine = new WebSocket(url);
  socket = mine;
  let gone = false;
  const close = () => {
    if (gone) return;
    gone = true;
    mine.close();
    lost();
  };
  mine.onmessage = (event: MessageEvent<string>) => {
    if (gone || over) return;
    const said = JSON.parse(event.data) as { type: string; why?: string };
    if (said.type === "live") {
      restart();
      live = true;
      wasLive = true;
      lostAt = 0;
      tell({ state: "live" });
      if (title) mine.send(JSON.stringify({ title }));
    } else if (said.type === "end") {
      const why = said.why ?? "error";
      // Our own earlier connection may still hold the place for some seconds.
      if (FINAL.has(why) || !wasLive) {
        gone = true;
        end(why);
      } else close();
    }
  };
  mine.onclose = close;
  mine.onerror = close;
}

function sound(pieces: Float32Array[]): void {
  if (!live || !encoder || !socket || socket.readyState !== WebSocket.OPEN) return;
  // Kept by the encoder until the next call: `send` copies it.
  const mp3 = encoder.encode(pieces);
  if (mp3.length > 0) socket.send(mp3 as Uint8Array<ArrayBuffer>);
  // Late sound is of no use: start again from now.
  if (socket.bufferedAmount > MAX_WAITING) socket.close();
}

self.onmessage = (event: MessageEvent<ToWorker>) => {
  const message = event.data;
  if (message.type === "start") {
    ({ url, rate, title } = message);
    message.port.onmessage = (piece: MessageEvent<Float32Array[]>) => sound(piece.data);
    loadEncoder().then(
      (made) => {
        encoder = made;
        connect();
      },
      () => end("error"),
    );
  } else if (message.type === "title") {
    title = message.title;
    if (live && socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify({ title }));
  } else {
    end("left");
  }
};
