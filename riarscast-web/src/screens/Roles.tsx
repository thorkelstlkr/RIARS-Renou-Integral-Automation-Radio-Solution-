import { useCallback, useEffect, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, ApiError, RoleInfo } from "../api";

const PERMISSIONS = [
  "view",
  "playback",
  "playlists",
  "library",
  "automation",
  "schedule",
  "ads",
  "rds",
  "upload",
  "users",
  "dj",
  "podcasts",
] as const;

type Permission = (typeof PERMISSIONS)[number];

function orderedPermissions(selected: ReadonlySet<string>): string[] {
  return PERMISSIONS.filter((permission) => permission === "view" || selected.has(permission));
}

function togglePermission(current: Set<string>, permission: Permission): Set<string> {
  if (permission === "view") return current;
  const next = new Set(current);
  if (next.has(permission)) next.delete(permission);
  else next.add(permission);
  return next;
}

interface PermissionChecksProps {
  selected: ReadonlySet<string>;
  disabled: boolean;
  onToggle: (permission: Permission) => void;
}

function PermissionChecks({ selected, disabled, onToggle }: PermissionChecksProps) {
  const { t } = useTranslation();
  return (
    <fieldset className="role-perms">
      <legend className="label">{t("rolesadmin.permissions")}</legend>
      {PERMISSIONS.map((permission) => (
        <label className="role-perm" key={permission}>
          <input
            type="checkbox"
            checked={permission === "view" || selected.has(permission)}
            disabled={disabled || permission === "view"}
            onChange={() => onToggle(permission)}
          />
          <span>{t("perm." + permission)}</span>
          <span className="muted">{t("permhint." + permission)}</span>
        </label>
      ))}
    </fieldset>
  );
}

export default function Roles() {
  const { t } = useTranslation();
  const [roles, setRoles] = useState<RoleInfo[] | null>(null);
  const [name, setName] = useState("");
  const [permissions, setPermissions] = useState<Set<string>>(() => new Set(["view"]));
  const [editing, setEditing] = useState<string | null>(null);
  const [editPermissions, setEditPermissions] = useState<Set<string>>(() => new Set());
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const handleFailure = useCallback(
    (caught: unknown) => {
      if (caught instanceof ApiError) {
        if (caught.message === "The role already exists") setError(t("rolesadmin.exists"));
        else if (caught.message === "The role is in use") setError(t("rolesadmin.in_use"));
        else if (caught.message === "Built-in roles cannot be changed") setError(t("rolesadmin.builtin_locked"));
        else if (caught.status === 403) setError(t("rolesadmin.forbidden"));
        else if (caught.status === 429 && caught.retryAfter !== undefined)
          setError(t("login.wait", { seconds: caught.retryAfter }));
        else setError(caught.message);
      } else {
        setError(t("common.error"));
      }
    },
    [t],
  );

  const load = useCallback(async () => {
    try {
      const list = await api<RoleInfo[]>("GET", "/api/roles");
      setRoles(list ?? []);
      setError(null);
    } catch (caught) {
      handleFailure(caught);
    }
  }, [handleFailure]);

  useEffect(() => {
    void load();
  }, [load]);

  const create = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || !name.trim()) return;
    setBusy(true);
    setError(null);
    try {
      await api<RoleInfo>("POST", "/api/roles", { name, permissions: orderedPermissions(permissions) });
      setName("");
      setPermissions(new Set(["view"]));
      await load();
    } catch (caught) {
      handleFailure(caught);
    } finally {
      setBusy(false);
    }
  };

  const startEdit = (role: RoleInfo) => {
    setEditing(role.name);
    setEditPermissions(new Set(role.permissions));
    setError(null);
  };

  const save = async (role: RoleInfo) => {
    if (busy) return;
    if (typeof role.users === "number" && role.users > 0) {
      if (!window.confirm(t("rolesadmin.warn_sessions", { count: role.users }))) return;
    }
    setBusy(true);
    setError(null);
    try {
      await api<RoleInfo>("PUT", `/api/roles/${encodeURIComponent(role.name)}`, {
        permissions: orderedPermissions(editPermissions),
      });
      setEditing(null);
      await load();
    } catch (caught) {
      handleFailure(caught);
    } finally {
      setBusy(false);
    }
  };

  const remove = async (role: RoleInfo) => {
    if (!window.confirm(t("rolesadmin.confirm_delete", { name: role.name }))) return;
    setBusy(true);
    setError(null);
    try {
      await api("DELETE", `/api/roles/${encodeURIComponent(role.name)}`);
      if (editing === role.name) setEditing(null);
      await load();
    } catch (caught) {
      handleFailure(caught);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="screen">
      <h1 className="screen-title">{t("rolesadmin.title")}</h1>
      <p className="muted">{t("rolesadmin.intro")}</p>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}

      {roles === null ? (
        <p className="muted">{t("common.loading")}</p>
      ) : (
        <ul className="user-list">
          {roles.map((role) => {
            const editingThis = editing === role.name;
            return (
              <li className="role-row" key={role.name}>
                <span className="role-name">{role.builtin ? t("roles." + role.name) : role.name}</span>
                {role.builtin && <span className="muted">{t("rolesadmin.builtin")}</span>}
                <span className="muted">
                  {role.permissions.map((permission) => t("perm." + permission)).join(", ")}
                </span>
                {typeof role.users === "number" && (
                  <span className="muted">{t("rolesadmin.users", { count: role.users })}</span>
                )}
                {!role.builtin && (
                  <>
                    <button type="button" className="btn" disabled={busy} onClick={() => startEdit(role)}>
                      {t("rolesadmin.edit")}
                    </button>
                    <button type="button" className="btn" disabled={busy} onClick={() => void remove(role)}>
                      {t("rolesadmin.delete")}
                    </button>
                  </>
                )}
                {editingThis && (
                  <>
                    <PermissionChecks
                      selected={editPermissions}
                      disabled={busy}
                      onToggle={(permission) =>
                        setEditPermissions((current) => togglePermission(current, permission))
                      }
                    />
                    <button
                      type="button"
                      className="btn btn-primary"
                      disabled={busy}
                      onClick={() => void save(role)}
                    >
                      {t("rolesadmin.save")}
                    </button>
                    <button type="button" className="btn" disabled={busy} onClick={() => setEditing(null)}>
                      {t("rolesadmin.cancel")}
                    </button>
                  </>
                )}
              </li>
            );
          })}
        </ul>
      )}

      <h2>{t("rolesadmin.new")}</h2>
      <form className="form card form-card" onSubmit={(event) => void create(event)}>
        <div className="field">
          <label className="label" htmlFor="role-name">
            {t("rolesadmin.name")}
          </label>
          <input
            id="role-name"
            type="text"
            autoComplete="off"
            maxLength={32}
            value={name}
            onChange={(event) => setName(event.target.value)}
            required
          />
          <span className="muted">{t("rolesadmin.name_hint")}</span>
        </div>
        <PermissionChecks
          selected={permissions}
          disabled={busy}
          onToggle={(permission) => setPermissions((current) => togglePermission(current, permission))}
        />
        <button type="submit" className="btn btn-primary" disabled={busy || !name.trim()}>
          {t("rolesadmin.create")}
        </button>
      </form>
    </section>
  );
}
