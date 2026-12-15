/** `@tauri-apps/api/event` for the web console. */
import { on } from "../src/events";

export type UnlistenFn = () => void;
export interface Event<T> { event: string; payload: T }

export async function listen<T>(event: string, handler: (event: Event<T>) => void): Promise<UnlistenFn> {
  return on(event, (payload) => handler({ event, payload: payload as T }));
}
