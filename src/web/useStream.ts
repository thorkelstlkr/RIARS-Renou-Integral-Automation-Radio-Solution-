import { useCallback, useEffect, useRef, useState } from "react";

/** `failed`: there is no signal, or it was lost. */
export type StreamState = "off" | "connecting" | "on" | "failed";

/** Hear a live stream as its listeners do. Each time it connects anew: a paused one would
 *  go on from where it was, behind what is on air. */
export function useStream(url: string): { state: StreamState; toggle: () => void } {
  const [state, setState] = useState<StreamState>("off");
  const audio = useRef<HTMLAudioElement | null>(null);

  const stop = useCallback((next: StreamState) => {
    const old = audio.current;
    audio.current = null;
    if (old) {
      old.pause();
      // Without this the browser goes on downloading.
      old.removeAttribute("src");
      old.load();
    }
    setState(next);
  }, []);

  useEffect(() => () => stop("off"), [stop, url]);

  const toggle = useCallback(() => {
    if (audio.current) { stop("off"); return; }
    const player = new Audio(`${url}?t=${Date.now()}`);
    audio.current = player;
    const mine = (then: () => void) => () => { if (audio.current === player) then(); };
    player.addEventListener("playing", mine(() => setState("on")));
    player.addEventListener("waiting", mine(() => setState("connecting")));
    player.addEventListener("ended", mine(() => stop("failed")));
    player.addEventListener("error", mine(() => stop("failed")));
    setState("connecting");
    player.play().catch(mine(() => stop("failed")));
  }, [stop, url]);

  return { state, toggle };
}
