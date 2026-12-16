import { useEffect, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import { IconDatabase, IconRefresh, IconServer, IconServer2 } from '@tabler/icons-react';
import { api, type ClusterStatus, type StorageReading } from '../api';

const externalDevices = [
  { key: 'nas', title: 'NAS', description: 'Registry privado', Icon: IconServer2 },
  { key: 'calypso', title: 'Calypso', description: 'PostgreSQL · Pigsty', Icon: IconDatabase },
] as const;

function ResourceUsage({ label, usage }: { label: string; usage?: number | null }) {
  const value = typeof usage === 'number' && Number.isFinite(usage) ? Math.min(100, Math.max(0, usage)) : null;
  return (
    <div className="min-w-0">
      <div className="flex justify-between gap-2 text-xs text-atlas-muted">
        <span>{label}</span><span className="tabular-nums">{value == null ? 'Sin datos' : value + ' %'}</span>
      </div>
      {value != null && (
        <>
          <meter aria-label={label} min={0} max={100} low={50} high={80} optimum={0} value={value} className="sr-only" />
          <div aria-hidden="true" className="mt-1 h-2 overflow-hidden rounded-full bg-atlas-mist">
            <span style={{ width: value + '%' }}
              className={`block h-full rounded-full ${value > 80 ? 'bg-red-600' : value > 50 ? 'bg-amber-500' : 'bg-emerald-600'}`} />
          </div>
        </>
      )}
    </div>
  );
}

const storageNumber = new Intl.NumberFormat('es-CO', { maximumFractionDigits: 1 });

function StorageUsage({ reading, fallback }: { reading?: StorageReading | null; fallback?: number | null }) {
  const storage = reading && reading.capacity_bytes > 0 ? reading : null;
  const usage = storage ? Math.round(storage.used_bytes / storage.capacity_bytes * 100) : fallback;
  const unit = storage && storage.capacity_bytes >= 1024 ** 4 ? 'TiB' : 'GiB';
  const divisor = unit === 'TiB' ? 1024 ** 4 : 1024 ** 3;
  return (
    <div className="space-y-1">
      <ResourceUsage label="Almacenamiento" usage={usage} />
      {storage && <p className="text-xs text-atlas-muted tabular-nums">
        {storageNumber.format(storage.used_bytes / divisor)} de {storageNumber.format(storage.capacity_bytes / divisor)} {unit} en uso
      </p>}
    </div>
  );
}

export default function ClusterPage() {
  const [cluster, setCluster] = useState<ClusterStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [refreshKey, setRefreshKey] = useState(0);
  const [error, setError] = useState('');
  const request = useRef<AbortController | null>(null);

  useEffect(() => {
    async function refresh() {
      if (request.current) return;
      const controller = new AbortController();
      request.current = controller;
      try {
        const next = await api.adminCluster(controller.signal);
        if (!next || !Array.isArray(next.nodes)) throw new Error('Respuesta de telemetría incompleta.');
        if (!controller.signal.aborted) {
          setCluster(next);
          setError('');
        }
      } catch (cause) {
        if (!controller.signal.aborted) {
          setError((cause as { status?: number }).status === 503
            ? 'La telemetría del clúster aún no está habilitada en Atlas.'
            : 'No se pudo actualizar el estado del clúster.');
        }
      } finally {
        if (request.current === controller) {
          request.current = null;
          if (!controller.signal.aborted) setLoading(false);
        }
      }
    }
    void refresh();
    const timer = window.setInterval(() => { if (!document.hidden) void refresh(); }, 15000);
    return () => {
      window.clearInterval(timer);
      request.current?.abort();
      request.current = null;
    };
  }, [refreshKey]);

  return (
    <div className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <h1 className="text-5xl leading-none">Estado del clúster</h1>
          <p className="mt-2 text-sm text-atlas-muted">Disponibilidad y utilización de los nodos de K3s.</p>
        </div>
        <div className="flex flex-wrap gap-2">
          <button type="button" disabled={loading} onClick={() => { setLoading(true); setRefreshKey((value) => value + 1); }}
            className="inline-flex items-center gap-2 rounded-full border border-atlas-mist px-3 py-2 text-sm hover:bg-atlas-mist disabled:opacity-50">
            <IconRefresh size={17} aria-hidden="true" /> Actualizar
          </button>
          <Link to="/admin/projects" className="rounded-full bg-atlas-red px-4 py-2 text-sm text-white hover:bg-atlas-ink">Ver proyectos</Link>
        </div>
      </header>
      {error && <p role="alert" className="rounded-xl border border-amber-200 bg-amber-50 p-4 text-sm text-amber-950">
        {error}{cluster ? ' Se conserva la última lectura.' : ''}
      </p>}
      {loading && !cluster && <p role="status" className="text-sm text-atlas-muted">Consultando el clúster…</p>}
      {cluster && (
        <section aria-labelledby="nodes-heading" className="space-y-5 rounded-2xl border border-atlas-mist bg-white p-5 text-atlas-ink sm:p-6">
          <h2 id="nodes-heading" className="text-4xl leading-none">Atlas</h2>
          {cluster.nodes.length ? (
            <ul className="grid gap-4 lg:grid-cols-3">
              {cluster.nodes.map((node) => (
                <li key={node.name} className="min-w-0 space-y-4 rounded-xl border border-atlas-mist p-4 text-atlas-ink sm:p-5">
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="flex min-w-0 items-start gap-3">
                      <span className="rounded-lg bg-slate-50 p-2"><IconServer size={20} aria-hidden="true" /></span>
                      <div><h3 className="break-all text-2xl leading-tight">{node.name}</h3><p className="text-xs text-atlas-muted">{node.role} · {node.architecture}</p></div>
                    </div>
                    <span className={`rounded-full px-2 py-1 text-xs font-semibold ${node.ready ? 'bg-emerald-50 text-emerald-800' : 'bg-amber-50 text-amber-950'}`}>
                      {node.ready ? 'Listo' : 'No listo'}
                    </span>
                  </div>
                  <ResourceUsage label="CPU" usage={node.cpu_percent} />
                  <ResourceUsage label="Memoria" usage={node.memory_percent} />
                  <StorageUsage reading={node.storage} fallback={node.storage_percent} />
                </li>
              ))}
            </ul>
          ) : <p className="text-sm text-atlas-muted">El servicio aún no reporta nodos.</p>}
          <p className="text-xs text-atlas-muted">Última lectura <time dateTime={cluster.observed_at}>{new Date(cluster.observed_at).toLocaleString('es-CO')}</time></p>
        </section>
      )}
      <section aria-label="Equipos externos al clúster" className="grid gap-4 md:grid-cols-2">
        {externalDevices.map(({ key, title, description, Icon }) => {
          const reading = cluster?.external_storage?.[key];
          const headingId = `device-${key}`;
          return (
            <article key={key} aria-labelledby={headingId}
              className="min-w-0 space-y-4 rounded-2xl border border-atlas-mist bg-white p-5 text-atlas-ink sm:p-6">
              <div className="flex items-start gap-3">
                <span className="rounded-lg bg-slate-50 p-2"><Icon size={20} aria-hidden="true" /></span>
                <div>
                  <h2 id={headingId} className="text-2xl leading-tight">{title}</h2>
                  <p className="text-xs text-atlas-muted">{description}</p>
                </div>
              </div>
              <StorageUsage reading={reading} />
              {reading && <p className="text-xs text-atlas-muted">
                Última lectura <time dateTime={reading.observed_at}>{new Date(reading.observed_at).toLocaleString('es-CO')}</time>
              </p>}
            </article>
          );
        })}
      </section>
    </div>
  );
}
