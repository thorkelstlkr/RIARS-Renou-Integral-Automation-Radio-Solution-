import { useEffect, useRef, useState } from "react";
import { liveStream, type LiveStream, type StreamState } from "./stream";

/** `liveStream` in a component; it stops when the component goes. */
export function useStream(url: string): { state: StreamState; toggle: () => void } {
  const [state, setState] = useState<StreamState>("off");
  const stream = useRef<LiveStream | null>(null);
  useEffect(() => {
    const live = liveStream(url, setState);
    stream.current = live;
    return () => live.stop();
  }, [url]);
  return { state, toggle: () => stream.current?.toggle() };
}
