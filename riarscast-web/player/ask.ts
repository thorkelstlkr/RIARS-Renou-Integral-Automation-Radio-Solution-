// A listener asks for a song (docs/riarscast-4a.md). The station searches its own library
// and says what comes of it; everything is written as text.
interface Song {
  id: number;
  title: string;
  artist: string;
}

/** Wait this long after the last key before searching. */
const PAUSE = 400;

const el = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;

/** The request form; the function it returns shows it or hides it. */
export function askForSongs(slug: string, texts: Record<string, string>): (shown: boolean) => void {
  const [open, form, search, answer, list] = [el("open"), el("form"), el<HTMLInputElement>("search"), el("answer"), el("songs")];
  open.textContent = texts.ask;
  search.placeholder = texts.search;
  search.setAttribute("aria-label", texts.search);
  let timer: number | undefined;
  let turn = 0;

  const say = (text: string) => {
    answer.textContent = text;
  };

  const ask = async (song: Song) => {
    turn += 1;
    list.replaceChildren();
    search.value = "";
    say("…");
    try {
      const response = await fetch(`/listen/${slug}/request`, {
        method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ id: song.id }),
      });
      const { result } = response.ok ? ((await response.json()) as { result: string }) : { result: response.status === 429 ? "wait" : "refused" };
      say(texts[result] ?? texts.refused);
    } catch {
      say(texts.refused);
    }
  };

  const find = async () => {
    const mine = ++turn;
    const q = search.value.trim();
    if (q.length < 2) {
      list.replaceChildren();
      return;
    }
    try {
      const response = await fetch(`/listen/${slug}/songs?q=${encodeURIComponent(q)}`);
      if (mine !== turn) return;
      const songs = response.ok ? ((await response.json()) as { songs: Song[] }).songs : [];
      if (mine !== turn) return;
      say(songs.length ? "" : response.ok ? texts.none : texts.refused);
      list.replaceChildren(...songs.map((song) => {
        const [row, button, artist] = [document.createElement("li"), document.createElement("button"), document.createElement("span")];
        button.type = "button";
        artist.textContent = song.artist;
        button.append(song.title, artist);
        button.addEventListener("click", () => void ask(song));
        row.append(button);
        return row;
      }));
    } catch { /* the next key asks again */ }
  };

  open.addEventListener("click", () => {
    form.hidden = !form.hidden;
    open.setAttribute("aria-expanded", String(!form.hidden));
    if (!form.hidden) search.focus();
  });
  search.addEventListener("input", () => {
    say("");
    clearTimeout(timer);
    timer = window.setTimeout(() => void find(), PAUSE);
  });
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    clearTimeout(timer);
    void find();
  });
  return (shown) => {
    el("ask").hidden = !shown;
  };
}
