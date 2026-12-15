/** `@tauri-apps/api/app` for the web console: the server's version. */
import { http } from "../src/http";

export const getVersion = async (): Promise<string> => (await http.get<{ version: string }>("/")).version;
