/** `@tauri-apps/api/core` for the web console: each command becomes an API request. */
import i18n from "i18next";
import { can, isHosted } from "../../src/platform";
import { needs } from "../src/access";
import { castCommands } from "../src/cast";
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
  // RIARSCast's own: its server checks what the user may do.
  if (isHosted && castCommands[command]) return (await castCommands[command](args)) as T;
  const run = commands[command];
  const need = needs(command);
  if (!run || (isHosted && need === "none")) throw `Not available in the web console (${command})`;
  // Not even asked: RIARSCast writes each refusal in its audit log.
  if (isHosted && !can(need as Exclude<typeof need, "none">)) throw i18n.t("web.notAllowed");
  if (!inOrder(command)) return (await run(args, http)) as T;
  const result = last.then(() => run(args, http));
  last = result.catch(() => {});
  return (await result) as T;
}
