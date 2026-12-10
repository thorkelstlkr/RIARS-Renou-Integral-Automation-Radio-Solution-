import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError, Session } from "../api";
import { CopyButton } from "./Secrets";

interface User {
  username: string;
  is_admin: boolean;
  created_at: number;
}

interface Invitation {
  username: string;
  created_at: number;
  expires_at: number;
}

interface Created {
  username: string;
  token: string;
  expires_at: number;
}

/** A date and time from seconds since 1970, in the reader's language. */
function when(seconds: number, lang: string): string {
  return new Date(seconds * 1000).toLocaleString(lang, { dateStyle: "medium", timeStyle: "short" });
}

/** The panel's address for an invitation; the token goes in the fragment, which browsers never send. */
function inviteLink(token: string): string {
  return `${location.origin}${location.pathname}#/invite/${encodeURIComponent(token)}`;
}

export default function Users({ session }: { session: Session }) {
  const { t, i18n } = useTranslation();
  const [users, setUsers] = useState<User[] | null>(null);
  const [invitations, setInvitations] = useState<Invitation[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [created, setCreated] = useState<Created | null>(null);

  const message = useCallback(
    (caught: unknown): string => {
      if (!(caught instanceof ApiError)) return t("common.error");
      switch (caught.message) {
        case "The user already exists":
          return t("admin.exists");
        case "Too many invitations":
          return t("admin.too_many");
        case "At least one administrator is needed":
          return t("admin.last_admin");
        default:
          return caught.status === 429 && caught.retryAfter ? t("login.wait", { seconds: caught.retryAfter }) : caught.message;
      }
    },
    [t],
  );

  const load = useCallback(async () => {
    try {
      const [list, waiting] = await Promise.all([
        api<User[]>("GET", "/api/users"),
        api<Invitation[]>("GET", "/api/invitations"),
      ]);
      setUsers(list ?? []);
      setInvitations(waiting ?? []);
    } catch (caught) {
      setError(message(caught));
    }
  }, [message]);

  useEffect(() => {
    void load();
  }, [load]);

  const run = async (key: string, work: () => Promise<unknown>) => {
    setBusy(key);
    setError(null);
    try {
      await work();
      await load();
    } catch (caught) {
      setError(message(caught));
    } finally {
      setBusy(null);
    }
  };

  const setAdmin = (user: User, admin: boolean) =>
    run(`admin:${user.username}`, () =>
      api(admin ? "PUT" : "DELETE", `/api/users/${encodeURIComponent(user.username)}/admin`),
    );

  const invite = async (event: FormEvent) => {
    event.preventDefault();
    const username = name.trim();
    if (!username) return;
    setCreated(null);
    await run("invite", async () => {
      const answer = await api<Created>("POST", "/api/invitations", { username });
      if (answer) setCreated(answer);
      setName("");
    });
  };

  const revoke = (username: string) =>
    run(`revoke:${username}`, async () => {
      await api("DELETE", `/api/invitations/${encodeURIComponent(username)}`);
      if (created?.username === username) setCreated(null);
    });

  return (
    <section className="screen">
      <h1 className="screen-title">{t("admin.title")}</h1>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}

      {users === null ? (
        <p className="muted">{t("common.loading")}</p>
      ) : (
        <ul className="user-list">
          {users.map((user) => (
            <li className="user-row" key={user.username}>
              <span className="user-name">
                {user.username}
                {user.username === session.username && <span className="muted"> {t("admin.you")}</span>}
              </span>
              <label className="user-role">
                <input
                  type="checkbox"
                  checked={user.is_admin}
                  disabled={user.username === session.username || busy === `admin:${user.username}`}
                  onChange={(event) => void setAdmin(user, event.target.checked)}
                />{" "}
                {t("roles.admin")}
              </label>
            </li>
          ))}
        </ul>
      )}

      <h2 className="section-title">{t("admin.invite_title")}</h2>
      <form className="form card form-card" onSubmit={(event) => void invite(event)}>
        <div className="field">
          <label className="label" htmlFor="invite-name">
            {t("users.username")}
          </label>
          <input
            id="invite-name"
            autoComplete="off"
            dir="ltr"
            value={name}
            onChange={(event) => setName(event.target.value)}
            required
          />
          <p className="muted">{t("admin.username_hint")}</p>
        </div>
        <div className="actions">
          <button type="submit" className="btn btn-primary" disabled={busy === "invite"}>
            {t("admin.invite")}
          </button>
        </div>
        {created && (
          <div className="secret">
            <p className="notice">
              {t("admin.invite_link", { username: created.username, date: when(created.expires_at, i18n.language) })}
            </p>
            <code className="secret-key" dir="ltr">
              {inviteLink(created.token)}
            </code>
            <CopyButton text={inviteLink(created.token)} label={t("secrets.copy")} />
          </div>
        )}
      </form>

      <h2 className="section-title">{t("admin.pending")}</h2>
      {invitations.length === 0 ? (
        <p className="muted">{t("admin.no_pending")}</p>
      ) : (
        <ul className="user-list">
          {invitations.map((invitation) => (
            <li className="user-row" key={invitation.username}>
              <span className="user-name">{invitation.username}</span>
              <span className="muted">{t("admin.expires", { date: when(invitation.expires_at, i18n.language) })}</span>
              <button
                type="button"
                className="btn"
                disabled={busy === `revoke:${invitation.username}`}
                onClick={() => void revoke(invitation.username)}
              >
                {t("admin.cancel_invite")}
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
