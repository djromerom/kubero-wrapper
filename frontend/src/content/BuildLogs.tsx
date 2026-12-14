import { useEffect, useState } from 'react';
import { api, type Build } from '../api';
import BuildsList from './BuildsList';

export default function BuildLogs({ id }: { id: string }) {
  const [open, setOpen] = useState(false);
  const [builds, setBuilds] = useState<Build[]>([]);
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    if (!open) return;
    let active = true;
    let busy = false;
    async function load() {
      if (busy || document.hidden) return;
      busy = true;
      setLoading(true);
      try {
        const entries = await api.listBuilds(id);
        if (active) {
          setBuilds(entries);
          setError('');
        }
      } catch (cause) {
        if (active) setError((cause as Error).message);
      } finally {
        busy = false;
        if (active) setLoading(false);
      }
    }
    void load();
    const interval = window.setInterval(() => void load(), 10000);
    return () => {
      active = false;
      window.clearInterval(interval);
    };
  }, [id, open]);

  return (
    <details className="rounded-xl border border-atlas-mist p-5" onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary className="cursor-pointer font-semibold">Logs de construcción</summary>
      <div className="mt-3 space-y-3">
        {error && <p role="alert" className="text-sm text-atlas-red">{error}</p>}
        {loading && !builds.length && <p role="status" className="text-sm text-atlas-muted">Consultando logs…</p>}
        {builds.length ? <BuildsList builds={builds} /> : !loading && !error &&
          <p className="text-sm text-atlas-muted">Atlas aún no tiene logs de construcción para este proyecto.</p>}
      </div>
    </details>
  );
}
