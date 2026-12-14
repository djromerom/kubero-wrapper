import { useEffect, useRef, useState } from 'react';
import { api, type GithubStatus, type User } from '../api';
import GithubButton from '../shared/GithubButton';
import {
  IconBrandGithub,
  IconFileText,
  IconLogout,
  IconUser,
} from '@tabler/icons-react';
import { Link, useNavigate } from 'react-router-dom';
import { useAuth } from '../login/AuthContext';

export default function ProfilePanel({
  user,
  githubStatus,
  onGithubStatusChange,
  onClose,
}: {
  user: User | null;
  githubStatus: GithubStatus | null;
  onGithubStatusChange: (status: GithubStatus) => void;
  onClose: () => void;
}) {
  const { logout } = useAuth();
  const navigate = useNavigate();
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const [disconnectError, setDisconnectError] = useState('');
  const disconnectDialog = useRef<HTMLDialogElement>(null);
  const cancelDisconnect = useRef<HTMLButtonElement>(null);
  const linked = githubStatus?.linked === true;

  useEffect(() => {
    window.localStorage.setItem('atlas.appearance', 'light');
  }, []);

  useEffect(() => {
    let active = true;
    api
      .githubStatus()
      .then((status) => {
        if (active) onGithubStatusChange(status);
      })
      .catch((cause) => { if (active) setError((cause as Error).message); })
      .finally(() => { if (active) setLoading(false); });
    return () => { active = false; };
  }, [onGithubStatusChange]);

  async function connectGithub() {
    setError('');
    setLoading(true);
    try {
      await api.githubConnect();
    } catch (cause) {
      setError((cause as Error).message);
    } finally {
      setLoading(false);
    }
  }

  function confirmDisconnect() {
    setDisconnectError('');
    disconnectDialog.current?.showModal();
    cancelDisconnect.current?.focus();
  }

  async function disconnectGithub() {
    if (loading) return;
    setDisconnectError('');
    setLoading(true);
    try {
      await api.githubDisconnect();
      onGithubStatusChange({ linked: false });
      disconnectDialog.current?.close();
    } catch (cause) {
      setDisconnectError((cause as Error).message);
    } finally {
      setLoading(false);
    }
  }

  const signOut = () => {
    logout();
    navigate('/login');
  };

  return (
    <section className="flex flex-col items-center gap-2">
      <div className="flex w-full items-center gap-3 text-left mb-4">
        <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-atlas-mist text-atlas-ink" aria-hidden="true">
          <IconUser size={20} stroke={1.8} />
        </div>
        <div className="min-w-0 flex-1">
          <h3 className="truncate text-sm font-semibold" title={user?.name}>
            {user?.name}
          </h3>
          <p className="truncate text-xs text-atlas-muted" title={user?.email}>
            {user?.email || 'Correo no disponible'}
          </p>
        </div>
      </div>
      <div className="grid w-full grid-cols-3 gap-2">
        <div className="min-w-0 col-span-2">
          <GithubButton linked={linked} login={githubStatus?.login ?? ''} disabled={loading || githubStatus === null} onClick={linked ? confirmDisconnect : connectGithub} />
        </div>
        <Link to="/docs" onClick={onClose} className="inline-flex items-center justify-center gap-1.5 rounded-lg bg-atlas-red p-2 text-xs font-semibold text-white focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-atlas-red">
          <IconFileText size={18} stroke={1.8} aria-hidden="true" className="shrink-0" />
          Docs
        </Link>
      </div>
      {error && (
        <p className="mt-3 text-xs text-atlas-red" role="alert">
          {error}
        </p>
      )}
      <dialog
        ref={disconnectDialog}
        aria-labelledby="disconnect-github-title"
        aria-describedby="disconnect-github-description"
        onCancel={(event) => { if (loading) event.preventDefault(); }}
        onKeyDown={(event) => { if (event.key === 'Escape') event.stopPropagation(); }}
        className="fixed inset-0 m-auto w-[calc(100%-2rem)] max-w-md rounded-2xl bg-white p-6 shadow-2xl backdrop:bg-black/45"
      >
        <span className="mb-4 inline-flex rounded-full bg-red-50 p-2.5 text-atlas-red">
          <IconBrandGithub size={24} aria-hidden="true" />
        </span>
        <h2 id="disconnect-github-title" className="text-3xl">Desvincular GitHub</h2>
        <p id="disconnect-github-description" className="mt-2 text-sm text-atlas-muted">
          Tendrás que vincular tu cuenta de nuevo para registrar repositorios en Atlas.
        </p>
        {disconnectError && (
          <p role="alert" className="mt-4 rounded-lg bg-red-50 p-3 text-sm text-atlas-red">{disconnectError}</p>
        )}
        <div className="mt-6 flex flex-wrap justify-end gap-3">
          <button ref={cancelDisconnect} type="button" disabled={loading} onClick={() => disconnectDialog.current?.close()}
            className="rounded-full border border-atlas-mist px-4 py-2 text-sm hover:bg-atlas-mist">
            Cancelar
          </button>
          <button type="button" disabled={loading} onClick={() => void disconnectGithub()}
            className="rounded-full bg-atlas-red px-4 py-2 text-sm font-semibold text-white hover:bg-atlas-ink disabled:opacity-50">
            {loading ? 'Desvinculando…' : 'Desvincular'}
          </button>
        </div>
      </dialog>
      {/*<div className="mt-5 grid w-full grid-cols-3 gap-1" role="group" aria-label="Apariencia">
        <button type="button" aria-pressed="true" className="flex flex-col items-center gap-1 rounded-lg border border-atlas-ink bg-atlas-ink px-1 py-2 text-[11px] font-medium text-white">
          <IconSunHigh size={20} stroke={2} aria-hidden="true" />
        </button>
        <button type="button" disabled title="Próximamente" className="flex flex-col items-center gap-1 rounded-lg border border-atlas-mist px-1 py-2 text-[11px] font-medium text-atlas-muted opacity-50">
          <IconMoon size={20} stroke={2} aria-hidden="true" />
        </button>
        <button type="button" disabled title="Próximamente" className="flex flex-col items-center gap-1 rounded-lg border border-atlas-mist px-1 py-2 text-[11px] font-medium text-atlas-muted opacity-50">
          <IconDeviceDesktop size={20} stroke={2} aria-hidden="true" />
        </button>
      </div>*/}
      <button type="button" onClick={signOut} className="flex w-full items-center justify-center gap-2 rounded-xl border border-black/15 px-3 py-3 text-sm font-semibold hover:bg-atlas-mist">
        <IconLogout size={20} stroke={1.8} aria-hidden="true" />
        Cerrar sesión
      </button>
    </section>
  );
}
