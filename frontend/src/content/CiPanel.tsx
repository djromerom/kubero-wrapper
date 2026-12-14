import { useState } from 'react';
import { api, type CiRun, type Project } from '../api';
import StatusBadge from './StatusBadge';

function ciBadge(status: string, technical: boolean) {
  if (!technical && status === 'published') return 'ci_succeeded';
  if (!technical && status === 'verifying') return 'ci_finishing';
  return `ci_${status}`;
}

export default function CiPanel({ project, runs, onRefresh, readOnly }: {
  project: Project; runs: CiRun[]; onRefresh: () => Promise<void>; readOnly: boolean;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const current = project.ci;
  const canRetry = !readOnly && current?.completed_at && ['failed', 'cancelled', 'blocked'].includes(current.status);
  async function retry() {
    setBusy(true); setError('');
    try { await api.retryCi(project.id); await onRefresh(); }
    catch (cause) { setError((cause as Error).message); }
    finally { setBusy(false); }
  }
  return (
    <section className="space-y-4 p-5" aria-label="Integración continua">
      <h2 className="text-xl">Integración continua (CI)</h2>
      {current ? <>
        <StatusBadge status={ciBadge(current.status, readOnly)} />
        {current.message && (readOnly || !['published', 'verifying'].includes(current.status)) &&
          <p className="text-sm text-atlas-muted">{current.message}</p>}
        <dl className="grid grid-cols-2 gap-3 break-all text-sm">
          <div><dt className="text-xs text-atlas-muted">Commit</dt><dd><code title={current.commit_sha}>{current.commit_sha.slice(0, 12)}</code></dd></div>
          {current.pipeline_number != null && <div><dt className="text-xs text-atlas-muted">Ejecución Woodpecker</dt><dd>#{current.pipeline_number}</dd></div>}
          <div><dt className="text-xs text-atlas-muted">Inicio</dt><dd><time dateTime={current.created_at}>{new Date(current.created_at).toLocaleString('es-CO')}</time></dd></div>
          {current.completed_at && <div><dt className="text-xs text-atlas-muted">Fin</dt><dd><time dateTime={current.completed_at}>{new Date(current.completed_at).toLocaleString('es-CO')}</time></dd></div>}
          {readOnly && <div><dt className="text-xs text-atlas-muted">Plataforma</dt><dd>{current.platform}</dd></div>}
          {readOnly && current.image_reference && <div className="col-span-2"><dt className="text-xs text-atlas-muted">Imagen verificada</dt><dd>{current.image_reference}</dd></div>}
        </dl>
        {readOnly && current.mode === 'repository-test' && <p className="text-sm text-amber-800">Ejecución del piloto con el pipeline del repositorio.</p>}
      </> : <p className="text-sm text-atlas-muted">Atlas aún no reporta una ejecución de CI para este proyecto.</p>}
      {runs.length > 0 && <details className="border-t border-atlas-mist pt-3"><summary className="cursor-pointer text-sm font-semibold">Historial de CI ({runs.length})</summary>
        <ul className="mt-3 space-y-3">{runs.map(run => <li key={run.id} className="flex flex-wrap items-center gap-3 text-xs"><StatusBadge status={ciBadge(run.status, readOnly)} /><code>{run.commit_sha.slice(0, 12)}</code><time dateTime={run.created_at}>{new Date(run.created_at).toLocaleString('es-CO')}</time></li>)}</ul>
      </details>}
      {canRetry && <button type="button" disabled={busy} onClick={() => void retry()} className="rounded-full bg-atlas-red px-4 py-2 text-sm text-white disabled:opacity-50">
        {busy ? 'Solicitando…' : 'Reintentar con la versión actual'}
      </button>}
      {error && <p role="alert" className="text-sm text-atlas-red">{error}</p>}
    </section>
  );
}
