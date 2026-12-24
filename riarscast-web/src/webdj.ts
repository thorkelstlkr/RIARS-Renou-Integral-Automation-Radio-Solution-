/**
 * A DJ live from the browser (docs/riarscast-4d.md). One for the whole panel, not of a
 * screen: moving around the panel does not cut the programme.
 *
 *   microphone -> gain --------------+-> mix -> limiter -> worklet -> worker (MP3, WebSocket)
 *   songs -> gain -> lowered (duck) -+                 \-> level meter
 *                                    \-> the DJ's headphones (songs only)
 */
import { api } from "./api";
import type { FromWorker, ToWorker } from "./webdjTypes";

export interface Song {
  id: number;
  name: string;
  file: File;
}

export type State = "off" | "starting" | "live" | "reconnecting";

export interface WebDj {
  slug: string | null;
  state: State;
  /** Why the last programme ended, one of `webdj.end_*`; `null` when the DJ stopped it. */
  why: string | null;
  micOpen: boolean;
  micVolume: number;
  musicVolume: number;
  duck: boolean;
  songs: Song[];
  /** The song in the player, and whether it sounds. */
  current: number | null;
  playing: boolean;
  /** A song this browser cannot play. */
  badSong: string | null;
  title: string;
}

/** The music under an open microphone. */
const DUCKED = 0.25;
/** Changes of volume take this long (seconds), so they do not click. */
const RAMP = 0.05;

let now: WebDj = {
  slug: null,
  state: "off",
  why: null,
  micOpen: true,
  micVolume: 1,
  musicVolume: 0.8,
  duck: true,
  songs: [],
  current: null,
  playing: false,
  badSong: null,
  title: "",
};
const listeners = new Set<() => void>();
const set = (change: Partial<WebDj>) => {
  now = { ...now, ...change };
  for (const listener of listeners) listener();
};

export const webDj = {
  subscribe(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
  get: () => now,
};

interface Desk {
  context: AudioContext;
  micGain: GainNode;
  musicGain: GainNode;
  duckGain: GainNode;
  analyser: AnalyserNode;
  player: HTMLAudioElement;
  worker: Worker;
  mic: { stream: MediaStream; node: MediaStreamAudioSourceNode } | null;
  timer: number;
}
let desk: Desk | null = null;
/** Changes with each start and stop: what an earlier start was waiting for is dropped. */
let run = 0;
let nextId = 1;

function volumes(): void {
  if (!desk) return;
  const at = desk.context.currentTime;
  desk.micGain.gain.setTargetAtTime(now.micOpen ? now.micVolume : 0, at, RAMP);
  desk.musicGain.gain.setTargetAtTime(now.musicVolume, at, RAMP);
  desk.duckGain.gain.setTargetAtTime(now.duck && now.micOpen ? DUCKED : 1, at, RAMP);
}

const openMic = (device: string, clean: boolean) =>
  navigator.mediaDevices.getUserMedia({
    audio: {
      deviceId: device ? { exact: device } : undefined,
      // What browsers do for calls spoils a radio voice, unless the DJ has no headphones.
      echoCancellation: clean,
      noiseSuppression: clean,
      autoGainControl: clean,
    },
  });

function connectMic(stream: MediaStream): void {
  if (!desk) return;
  desk.mic?.node.disconnect();
  desk.mic?.stream.getTracks().forEach((track) => track.stop());
  const node = desk.context.createMediaStreamSource(stream);
  node.connect(desk.micGain);
  desk.mic = { stream, node };
}

/** The peak of the last moments of what goes out, from 0 to 1. */
export function level(): number {
  if (!desk) return 0;
  const samples = new Float32Array(desk.analyser.fftSize);
  desk.analyser.getFloatTimeDomainData(samples);
  return samples.reduce((peak, sample) => Math.max(peak, Math.abs(sample)), 0);
}

const warn = (event: BeforeUnloadEvent) => event.preventDefault();

function finish(why: string | null): void {
  run += 1;
  const old = desk;
  desk = null;
  if (old) {
    window.clearInterval(old.timer);
    old.worker.postMessage({ type: "stop" } satisfies ToWorker);
    // It says goodbye to the server first.
    window.setTimeout(() => old.worker.terminate(), 1000);
    old.mic?.stream.getTracks().forEach((track) => track.stop());
    old.player.pause();
    if (old.player.src) URL.revokeObjectURL(old.player.src);
    void old.context.close();
  }
  window.removeEventListener("beforeunload", warn);
  set({ state: "off", why, current: null, playing: false });
}

/** Go live in `slug`. Call it from a click: browsers give no sound otherwise. */
export async function goLive(slug: string, device: string, clean: boolean): Promise<void> {
  if (now.state !== "off") return;
  const mine = ++run;
  set({ slug, state: "starting", why: null, badSong: null });
  if (!navigator.mediaDevices || typeof AudioWorkletNode === "undefined") return finish("secure");
  const context = new AudioContext({ latencyHint: "playback" });
  let stream: MediaStream;
  try {
    stream = await openMic(device, clean);
  } catch {
    void context.close();
    if (mine === run) finish("mic");
    return;
  }
  try {
    await context.audioWorklet.addModule("/dj-worklet.js");
    await context.resume();
  } catch {
    stream.getTracks().forEach((track) => track.stop());
    void context.close();
    if (mine === run) finish("error");
    return;
  }
  if (mine !== run) {
    stream.getTracks().forEach((track) => track.stop());
    void context.close();
    return;
  }

  const [micGain, musicGain, duckGain, mix, trim] = Array.from({ length: 5 }, () => context.createGain());
  micGain.gain.value = 0;
  const limiter = new DynamicsCompressorNode(context, { threshold: -3, knee: 0, ratio: 20, attack: 0.003, release: 0.25 });
  // Browsers raise what comes out of it by some 2 dB.
  trim.gain.value = 0.75;
  const analyser = new AnalyserNode(context, { fftSize: 2048 });
  const capture = new AudioWorkletNode(context, "capture", {
    numberOfInputs: 1,
    channelCount: 2,
    channelCountMode: "explicit",
    channelInterpretation: "speakers",
  });
  const player = new Audio();
  context.createMediaElementSource(player).connect(musicGain);
  musicGain.connect(context.destination);
  musicGain.connect(duckGain).connect(mix);
  micGain.connect(mix);
  mix.connect(limiter).connect(trim).connect(capture);
  trim.connect(analyser);
  // Silence: only so the browser runs it.
  capture.connect(context.destination);

  const channel = new MessageChannel();
  capture.port.postMessage(channel.port1, [channel.port1]);
  const worker = new Worker("/dj-worker.js", { type: "module" });
  worker.onmessage = (event: MessageEvent<FromWorker>) => {
    if (mine !== run) return;
    if (event.data.state === "ended") finish(event.data.why);
    else set({ state: event.data.state });
  };
  worker.onerror = () => {
    if (mine === run) finish("error");
  };
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  const start: ToWorker = {
    type: "start",
    url: `${scheme}://${location.host}/api/stations/${encodeURIComponent(slug)}/dj/live`,
    rate: context.sampleRate,
    title: now.title,
    port: channel.port2,
  };
  worker.postMessage(start, [channel.port2]);

  player.onended = () => step(1);
  player.onerror = () => {
    const song = now.songs.find((song) => song.id === now.current);
    if (!song) return;
    set({ badSong: song.name });
    step(1);
  };
  // The session of the panel ends without use, and the programme with it.
  const timer = window.setInterval(() => {
    void api("GET", `/api/stations/${encodeURIComponent(slug)}/dj`).catch(() => undefined);
  }, 60_000);
  desk = { context, micGain, musicGain, duckGain, analyser, player, worker, mic: null, timer };
  connectMic(stream);
  volumes();
  window.addEventListener("beforeunload", warn);
}

export function stopLive(): void {
  if (now.state !== "off") finish(null);
}

/** The next to sign in on this page finds nothing of this DJ. */
export function dropWebDj(): void {
  stopLive();
  set({ slug: null, why: null, songs: [], title: "", badSong: null });
}

/** Another microphone, or the same one treated otherwise, without leaving the air. */
export async function changeMic(device: string, clean: boolean): Promise<boolean> {
  const mine = run;
  if (!desk) return true;
  try {
    const stream = await openMic(device, clean);
    if (mine === run) connectMic(stream);
    else stream.getTracks().forEach((track) => track.stop());
    return true;
  } catch {
    return false;
  }
}

export function change(what: Partial<Pick<WebDj, "micOpen" | "micVolume" | "musicVolume" | "duck">>): void {
  set(what);
  volumes();
}

export function setTitle(title: string): void {
  set({ title });
  desk?.worker.postMessage({ type: "title", title } satisfies ToWorker);
}

export function addSongs(files: Iterable<File>): void {
  const added = Array.from(files, (file) => ({ id: nextId++, name: file.name.replace(/\.[^.]+$/, ""), file }));
  set({ songs: [...now.songs, ...added], badSong: null });
}

export function removeSong(id: number): void {
  if (id === now.current) step(1);
  set({ songs: now.songs.filter((song) => song.id !== id) });
}

export function playSong(id: number): void {
  const song = now.songs.find((song) => song.id === id);
  if (!desk || !song) return;
  if (desk.player.src) URL.revokeObjectURL(desk.player.src);
  desk.player.src = URL.createObjectURL(song.file);
  set({ current: id, playing: true });
  setTitle(song.name);
  // What it cannot play arrives in `onerror`.
  void desk.player.play().catch(() => undefined);
}

export function togglePlay(): void {
  if (!desk || now.current === null) {
    const first = now.songs[0];
    if (first) playSong(first.id);
    return;
  }
  if (now.playing) desk.player.pause();
  else void desk.player.play().catch(() => undefined);
  set({ playing: !now.playing });
}

/** To the song after the one in the player; silence after the last. */
export function step(by: number): void {
  const next = now.songs[now.songs.findIndex((song) => song.id === now.current) + by];
  if (now.current !== null && next) return playSong(next.id);
  if (desk) desk.player.pause();
  set({ current: null, playing: false });
}
