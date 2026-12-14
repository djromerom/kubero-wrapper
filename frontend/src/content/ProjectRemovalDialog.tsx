import { useEffect, useRef, useState, type FormEvent } from 'react';
import { IconTrash } from '@tabler/icons-react';
import { api, type Project } from '../api';

export default function ProjectRemovalDialog({ project, admin = false, onClose, onResolved }: {
  project: Project;
  admin?: boolean;
  onClose: () => void;
  onResolved: (deleted: boolean, message: string) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  async function remove(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError('');
    try {
      const result = await (admin ? api.adminDeleteProject(project.id) : api.deleteProject(project.id));
      onResolved(result.deleted === true, result.deleted === true
        ? 'El proyecto se eliminó del listado de Atlas.'
        : result.message || 'Atlas recibió la solicitud de eliminación.');
    } catch (cause) {
      setError((cause as Error).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <dialog ref={dialog} aria-labelledby="remove-title" aria-describedby="remove-description"
      onCancel={(event) => { event.preventDefault(); if (!busy) onClose(); }}
      className="fixed inset-0 m-auto w-[calc(100%-2rem)] max-w-md rounded-2xl bg-white p-6 shadow-2xl backdrop:bg-black/45">
      <form onSubmit={(event) => void remove(event)}>
        <span className="mb-4 inline-flex rounded-lg bg-red-50 p-2 text-atlas-red"><IconTrash size={22} aria-hidden="true" /></span>
        <h2 id="remove-title" className="text-3xl">Eliminar proyecto</h2>
        <p id="remove-description" className="mt-2 text-sm text-atlas-muted">
          Solicitarás la eliminación de <strong className="text-atlas-ink">{project.name}</strong>. La retirada de sus recursos puede interrumpir el acceso a la aplicación.
        </p>
        {error && <p role="alert" className="mt-4 rounded-lg bg-red-50 p-3 text-sm text-atlas-red">{error}</p>}
        <div className="mt-6 flex flex-wrap justify-end gap-3">
          <button type="button" autoFocus disabled={busy} onClick={onClose} className="rounded-lg border border-atlas-mist px-4 py-2 text-sm hover:bg-atlas-mist">Cancelar</button>
          <button type="submit" disabled={busy} className="rounded-lg bg-atlas-red px-4 py-2 text-sm font-semibold text-white hover:bg-atlas-ink disabled:opacity-50">
            {busy ? 'Solicitando…' : 'Confirmar eliminación'}
          </button>
        </div>
      </form>
    </dialog>
  );
}
