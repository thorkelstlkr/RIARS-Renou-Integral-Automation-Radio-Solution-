/** `@tauri-apps/api/core` for the web console: each command becomes an API request. */
import { commands, type Args } from "../src/commands";
import { http } from "../src/http";

// The browser sends requests in parallel, so a later click could overtake an earlier one:
// two songs added in the wrong order, or Play before the song it should play. The commands
// that change the list or start a song wait for each other. Pause and Stop do not: they
// must work at once.
const READS = ["playlist_changes", "playlist_tabs", "playlist_tab_get", "playlists_list"];
const inOrder = (command: string) =>
  command === "engine_play" || command === "engine_next" || (/^playlists?_/.test(command) && !READS.includes(command));
let last: Promise<unknown> = Promise.resolve();

export async function invoke<T = unknown>(command: string, args: Args = {}): Promise<T> {
  const run = commands[command];
  if (!run) throw `Not available in the web console (${command})`;
  if (!inOrder(command)) return (await run(args, http)) as T;
  const result = last.then(() => run(args, http));
  last = result.catch(() => {});
  return (await result) as T;
}
