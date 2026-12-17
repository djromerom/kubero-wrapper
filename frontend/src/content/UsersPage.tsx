import { useEffect, useRef, useState, type FormEvent } from 'react';
import { api, type AssignableRole, type User, type UserPage } from '../api';
import { useAuth } from '../login/AuthContext';
import { controlClassName } from '../shared/formStyles';

const roles = {
  atlas: 'Atlas',
  admin: 'Administrador',
  developer: 'Desarrollador',
};
const pageSize = 25;

export default function UsersPage() {
  const { user: viewer } = useAuth();
  const canManageUsers = viewer?.role === 'atlas';
  const [search, setSearch] = useState('');
  const [query, setQuery] = useState({ text: '', offset: 0 });
  const [page, setPage] = useState<UserPage | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [selection, setSelection] = useState<{ user: User; role: AssignableRole } | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    setError('');
    api.atlasListUsers(query.text, query.offset, controller.signal)
      .then((result) => { if (!controller.signal.aborted) setPage(result); })
      .catch((cause: Error) => { if (!controller.signal.aborted) setError(cause.message); })
      .finally(() => { if (!controller.signal.aborted) setLoading(false); });
    return () => controller.abort();
  }, [query]);

  function findUsers(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setQuery({ text: search.trim(), offset: 0 });
  }

  function saved(user: User) {
    setPage((current) => current && {
      ...current,
      users: current.users.map((entry) => entry.id === user.id ? user : entry),
    });
    setSelection(null);
    setNotice(`Rol de ${user.name} actualizado a ${roles[user.role]}.`);
  }

  return (
    <div className="space-y-6">
      <header>
        <h1 className="text-5xl leading-none">Usuarios</h1>
      </header>
      <form onSubmit={findUsers} role="search" className="flex max-w-lg items-end gap-3">
        <label className="grid min-w-0 flex-1 gap-1 text-sm">
          Nombre o correo
          <input type="search" value={search} maxLength={255} className={controlClassName}
            onChange={(event) => setSearch(event.target.value)} />
        </label>
        <button type="submit" className="rounded-full bg-atlas-red px-4 py-2 text-sm font-semibold text-white hover:bg-atlas-ink">
          Buscar
        </button>
      </form>
      {notice && <p role="status" className="text-sm text-emerald-800">{notice}</p>}
      {loading && <p role="status" className="text-sm text-atlas-muted">Consultando usuarios…</p>}
      {error && <div role="alert" className="flex flex-wrap items-center gap-3 rounded-xl bg-red-50 p-4 text-sm text-atlas-red">
        <span>{error}</span>
        <button type="button" className="font-semibold underline" onClick={() => setQuery({ ...query })}>Reintentar</button>
      </div>}
      {!loading && !error && page?.users.length === 0 && <p className="text-sm text-atlas-muted">No se encontraron usuarios.</p>}
      {!loading && !error && page && page.users.length > 0 && (
        <div className="overflow-x-auto rounded-2xl border border-atlas-mist">
          <table className="w-full text-left text-sm">
            <thead className="bg-atlas-mist/50">
              <tr>
                <th scope="col" className="px-4 py-3">Cuenta</th>
                <th scope="col" className="px-4 py-3">Rol</th>
                {canManageUsers && <th scope="col" className="px-4 py-3 text-right">Acción</th>}
              </tr>
            </thead>
            <tbody className="divide-y divide-atlas-mist">
              {page.users.map((user) => {
                const nextRole = user.role === 'admin' ? 'developer' : 'admin';
                const action = nextRole === 'admin' ? 'Hacer administrador' : 'Devolver a desarrollador';
                return (
                  <tr key={user.id}>
                    <td className="min-w-40 px-4 py-3">
                      <p className="font-semibold">{user.name}</p>
                      <p className="wrap-anywhere text-xs text-atlas-muted">{user.email}</p>
                    </td>
                    <td className="px-4 py-3">
                      <span className="rounded-full bg-atlas-mist px-2.5 py-1 text-xs font-semibold">{roles[user.role]}</span>
                    </td>
                    {canManageUsers && <td className="px-4 py-3 text-right">
                      {user.role !== 'atlas' && (
                        <button type="button" aria-label={`${action} a ${user.email}`}
                          className="rounded-full border border-atlas-mist px-3 py-1.5 text-sm hover:bg-atlas-mist"
                          onClick={() => { setNotice(''); setSelection({ user, role: nextRole }); }}>
                          {action}
                        </button>
                      )}
                    </td>}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      {!loading && !error && page && (query.offset > 0 || page.has_more) && (
        <nav aria-label="Páginas de usuarios" className="flex items-center justify-end gap-3 text-sm">
          <button type="button" disabled={query.offset === 0}
            className="rounded-full border border-atlas-mist px-3 py-1.5 disabled:opacity-50"
            onClick={() => setQuery({ ...query, offset: query.offset - pageSize })}>Anterior</button>
          <button type="button" disabled={!page.has_more}
            className="rounded-full border border-atlas-mist px-3 py-1.5 disabled:opacity-50"
            onClick={() => setQuery({ ...query, offset: query.offset + pageSize })}>Siguiente</button>
        </nav>
      )}
      {canManageUsers && selection && <RoleDialog {...selection} onClose={() => setSelection(null)} onSave={saved} />}
    </div>
  );
}

function RoleDialog({ user, role, onClose, onSave }: {
  user: User;
  role: AssignableRole;
  onClose: () => void;
  onSave: (user: User) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError('');
    try {
      onSave(await api.atlasChangeUserRole(user.id, role));
    } catch (cause) {
      setError((cause as Error).message);
      setBusy(false);
    }
  }

  return (
    <dialog ref={dialog} aria-labelledby="role-title" aria-describedby="role-description"
      onCancel={(event) => { event.preventDefault(); if (!busy) onClose(); }}
      className="fixed inset-0 m-auto w-[calc(100%-2rem)] max-w-md rounded-2xl bg-white p-6 shadow-2xl backdrop:bg-black/45">
      <form onSubmit={save}>
        <h2 id="role-title" className="text-3xl">{role === 'admin' ? 'Hacer administrador' : 'Devolver a desarrollador'}</h2>
        <p id="role-description" className="mt-2 wrap-anywhere text-sm text-atlas-muted">
          El rol de <strong className="text-atlas-ink">{user.email}</strong> cambiará a {roles[role]}.
        </p>
        {error && <p role="alert" className="mt-4 rounded-lg bg-red-50 p-3 text-sm text-atlas-red">{error}</p>}
        <div className="mt-6 flex flex-wrap justify-end gap-3">
          <button type="button" autoFocus disabled={busy} onClick={onClose}
            className="rounded-full border border-atlas-mist px-4 py-2 text-sm hover:bg-atlas-mist">Cancelar</button>
          <button type="submit" disabled={busy}
            className="rounded-full bg-atlas-red px-4 py-2 text-sm font-semibold text-white hover:bg-atlas-ink disabled:opacity-50">
            {busy ? 'Guardando…' : 'Confirmar cambio'}
          </button>
        </div>
      </form>
    </dialog>
  );
}
