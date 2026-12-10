import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError, StationRole, StationUser } from "../api";

interface StationUsersProps {
  slug: string;
  onBack: () => void;
}

export default function StationUsers({ slug, onBack }: StationUsersProps) {
  const { t } = useTranslation();
  const [users, setUsers] = useState<StationUser[] | null>(null);
  const [username, setUsername] = useState("");
  const [role, setRole] = useState<StationRole>("viewer");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const encoded = encodeURIComponent(slug);

  const handleFailure = useCallback(
    (caught: unknown) => {
      if (caught instanceof ApiError) {
        if (caught.status === 403) setError(t("users.forbidden"));
        else if (caught.status === 404) setError(t("users.not_found"));
        else setError(caught.message);
      } else {
        setError(t("common.error"));
      }
    },
    [t],
  );

  const load = useCallback(async () => {
    try {
      const list = await api<StationUser[]>("GET", `/api/stations/${encoded}/roles`);
      setUsers(list ?? []);
      setError(null);
    } catch (caught) {
      handleFailure(caught);
    }
  }, [encoded, handleFailure]);

  useEffect(() => {
    void load();
  }, [load]);

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || !username) return;
    setBusy(true);
    setError(null);
    try {
      await api("PUT", `/api/stations/${encoded}/roles/${encodeURIComponent(username)}`, { role });
      setUsername("");
      setRole("viewer");
      await load();
    } catch (caught) {
      handleFailure(caught);
    } finally {
      setBusy(false);
    }
  };

  const remove = async (name: string) => {
    setBusy(true);
    setError(null);
    try {
      await api("DELETE", `/api/stations/${encoded}/roles/${encodeURIComponent(name)}`);
      await load();
    } catch (caught) {
      handleFailure(caught);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="screen">
      <div className="screen-head">
        <button type="button" className="link-button" onClick={onBack}>
          {t("station.back")}
        </button>
      </div>
      <h1 className="screen-title">{t("users.title")}</h1>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}

      {users === null ? (
        <p className="muted">{t("common.loading")}</p>
      ) : users.length === 0 ? (
        <p className="muted">{t("users.none")}</p>
      ) : (
        <ul className="user-list">
          {users.map((user) => (
            <li className="user-row" key={user.username}>
              <span className="user-name">{user.username}</span>
              <span className="user-role">{t("roles." + user.role)}</span>
              <button
                type="button"
                className="btn"
                disabled={busy}
                onClick={() => void remove(user.username)}
              >
                {t("users.remove")}
              </button>
            </li>
          ))}
        </ul>
      )}

      <form className="form card form-card" onSubmit={(event) => void save(event)}>
        <div className="field">
          <label className="label" htmlFor="user-username">
            {t("users.username")}
          </label>
          <input
            id="user-username"
            type="text"
            autoComplete="off"
            value={username}
            onChange={(event) => setUsername(event.target.value)}
            required
          />
        </div>
        <div className="field">
          <label className="label" htmlFor="user-role">
            {t("users.role")}
          </label>
          <select
            id="user-role"
            value={role}
            onChange={(event) => setRole(event.target.value as StationRole)}
          >
            <option value="manager">{t("roles.manager")}</option>
            <option value="viewer">{t("roles.viewer")}</option>
          </select>
        </div>
        <button type="submit" className="btn btn-primary" disabled={busy || !username}>
          {t("users.save")}
        </button>
      </form>
    </section>
  );
}
