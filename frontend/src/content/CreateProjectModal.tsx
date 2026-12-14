import { useEffect, useRef, useState, type FormEvent } from 'react';
import { IconX } from '@tabler/icons-react';
import { api, type GithubRepository, type Project } from '../api';
import { controlClassName, fieldClassName, fieldLabelClassName, selectControlClassName } from '../shared/formStyles';

export default function CreateProjectModal({ repositories, onClose, onCreated }: {
  repositories: GithubRepository[];
  onClose: () => void;
  onCreated: (project: Project) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const requestId = useRef(crypto.randomUUID());
  const registrationPayload = useRef('');
  const branchRequest = useRef({ sequence: 0 });
  const [repo, setRepo] = useState('');
  const [branches, setBranches] = useState<string[]>([]);
  const [branch, setBranch] = useState('');
  const [name, setName] = useState('');
  const [purpose, setPurpose] = useState('');
  const [loadingBranches, setLoadingBranches] = useState(false);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    const element = dialog.current;
    const request = branchRequest.current;
    element?.showModal();
    return () => {
      request.sequence++;
      element?.close();
    };
  }, []);

  async function selectRepository(value: string) {
    const request = branchRequest.current;
    const attempt = ++request.sequence;
    setRepo(value);
    setBranch('');
    setBranches([]);
    setError('');
    setLoadingBranches(Boolean(value));
    if (!value) return;
    const [owner, repository] = value.split('/');
    try {
      const result = await api.listGithubBranches(owner, repository);
      if (attempt !== request.sequence) return;
      const names = result.branches.map((entry) => entry.name);
      setBranches(names);
      setBranch(names.find((entry) => entry === 'main') || names[0] || '');
      if (!names.length) setError('El repositorio aún no tiene una rama para desplegar.');
    } catch (cause) {
      if (attempt === request.sequence) setError((cause as Error).message);
    } finally {
      if (attempt === request.sequence) setLoadingBranches(false);
    }
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (sending || !repo || !branch) return;
    const payload = {
      name: name.trim(),
      repo_url: 'https://github.com/' + repo,
      branch,
      requested_subdomain: '',
      purpose: purpose.trim(),
    };
    if (!payload.name || !payload.purpose) {
      setError('Completa el nombre y el propósito del proyecto.');
      return;
    }
    const serialized = JSON.stringify(payload);
    if (registrationPayload.current && registrationPayload.current !== serialized) requestId.current = crypto.randomUUID();
    registrationPayload.current = serialized;
    setSending(true);
    setError('');
    try {
      const project = await api.createProject({ ...payload, request_id: requestId.current });
      onCreated(project);
    } catch (cause) {
      setError((cause as Error).message);
    } finally {
      setSending(false);
    }
  }

  return (
    <dialog ref={dialog} aria-labelledby="new-project-title"
      onCancel={(event) => { event.preventDefault(); if (!sending) onClose(); }}
      className="fixed inset-0 m-auto w-[calc(100%-2rem)] max-w-lg max-h-[calc(100dvh-2rem)] rounded-2xl bg-white shadow-2xl backdrop:bg-black/45">
      <form onSubmit={(event) => void submit(event)}>
        <header className="flex items-start justify-between gap-4 border-b border-atlas-mist p-5 sm:p-6">
          <div>
            <h2 id="new-project-title" className="text-3xl leading-none">Registrar proyecto</h2>
            <p className="mt-2 text-sm text-atlas-muted">Atlas inicia el despliegue al registrar la rama y asigna la URL automáticamente.</p>
          </div>
          <button type="button" aria-label="Cerrar" onClick={onClose} disabled={sending} className="rounded-md p-1 hover:bg-atlas-mist">
            <IconX size={20} aria-hidden="true" />
          </button>
        </header>
        <div className="grid gap-4 p-5 sm:p-6">
          <label className={fieldClassName}>
            <span className={fieldLabelClassName}>Repositorio</span>
            <select required autoFocus value={repo} onChange={(event) => void selectRepository(event.target.value)} className={selectControlClassName}>
              <option value="">Selecciona un repositorio</option>
              {repositories.map(({ full_name }) => <option key={full_name} value={full_name}>{full_name}</option>)}
            </select>
          </label>
          <label className={fieldClassName}>
            <span className={fieldLabelClassName}>Rama</span>
            <select required disabled={!repo || loadingBranches} value={branch} onChange={(event) => setBranch(event.target.value)} className={selectControlClassName}>
              <option value="">{loadingBranches ? 'Cargando ramas…' : 'Selecciona una rama'}</option>
              {branches.map((item) => <option key={item}>{item}</option>)}
            </select>
          </label>
          <label className={fieldClassName}>
            <span className={fieldLabelClassName}>Nombre</span>
            <input required minLength={3} maxLength={50} value={name} onChange={(event) => setName(event.target.value)} placeholder="Mi aplicación" className={controlClassName} />
          </label>
          <label className={fieldClassName}>
            <span className={fieldLabelClassName}>Propósito</span>
            <textarea required rows={2} value={purpose} onChange={(event) => setPurpose(event.target.value)} placeholder="Qué hace la aplicación y para quién" className={controlClassName} />
          </label>
          {error && <p role="alert" className="text-sm text-atlas-red">{error}</p>}
        </div>
        <footer className="flex justify-end gap-3 border-t border-atlas-mist p-5 sm:p-6">
          <button type="button" onClick={onClose} disabled={sending} className="rounded-lg px-4 py-2 text-sm hover:bg-atlas-mist">Cancelar</button>
          <button type="submit" disabled={sending || loadingBranches || !branch} className="rounded-lg bg-atlas-red px-4 py-2 text-sm font-semibold text-white hover:bg-atlas-ink disabled:opacity-50">
            {sending ? 'Registrando…' : 'Registrar y desplegar'}
          </button>
        </footer>
      </form>
    </dialog>
  );
}
