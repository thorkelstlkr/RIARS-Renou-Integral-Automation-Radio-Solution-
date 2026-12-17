/** `failed`: there is no signal, or it was lost. */
export type StreamState = "off" | "connecting" | "on" | "failed";

export interface LiveStream { toggle: () => void; stop: () => void }

/** Hear a live stream as its listeners do. Each time it connects anew: a paused one would
 *  go on from where it was, behind what is on air. */
export function liveStream(url: string, onState: (state: StreamState) => void): LiveStream {
  let audio: HTMLAudioElement | null = null;

  const stop = (next: StreamState) => {
    const old = audio;
    audio = null;
    if (old) {
      old.pause();
      // Without this the browser goes on downloading.
      old.removeAttribute("src");
      old.load();
    }
    onState(next);
  };

  const toggle = () => {
    if (audio) { stop("off"); return; }
    const player = new Audio(`${url}?t=${Date.now()}`);
    audio = player;
    const mine = (then: () => void) => () => { if (audio === player) then(); };
    player.addEventListener("playing", mine(() => onState("on")));
    player.addEventListener("waiting", mine(() => onState("connecting")));
    player.addEventListener("ended", mine(() => stop("failed")));
    player.addEventListener("error", mine(() => stop("failed")));
    onState("connecting");
    // A browser may refuse sound nobody asked for with a click: that is not a lost signal.
    player.play().catch((e: unknown) => mine(() => stop(e instanceof DOMException && e.name === "NotAllowedError" ? "off" : "failed"))());
  };

  return { toggle, stop: () => stop("off") };
}
