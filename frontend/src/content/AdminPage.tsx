import { useState } from 'react';
import { Link } from 'react-router-dom';
import { IconArrowUpRight, IconSearch, IconTrash } from '@tabler/icons-react';
import type { Project } from '../api';
import { controlClassName, selectControlClassName } from '../shared/formStyles';
import { useToast } from '../shared/ToastProvider';
import ProjectRemovalDialog from './ProjectRemovalDialog';
import { appUrl, projectStage, projectStages } from './projectStages';
import { useProjects } from './useProjects';

const storageFormat = new Intl.NumberFormat('es-CO', { maximumFractionDigits: 1 });

function formatStorage(bytes?: number | null) {
  if (bytes == null) return 'Sin medición';
  return bytes >= 2 ** 30
    ? storageFormat.format(bytes / 2 ** 30) + ' GiB'
    : storageFormat.format(bytes / 2 ** 20) + ' MiB';
}

export default function AdminPage() {
  const { projects, loading, error, refresh } = useProjects(true);
  const showToast = useToast();
  const [filter, setFilter] = useState('all');
  const [query, setQuery] = useState('');
  const [sort, setSort] = useState('recent');
  const [removing, setRemoving] = useState<Project | null>(null);
  const search = query.trim().toLocaleLowerCase();
  const visible = projects.map((project) => ({
    project,
    stage: projectStages.find(({ id }) => id === projectStage(project, project.deploymentStatus))!,
    url: appUrl(project, project.deploymentStatus),
  })).filter(({ project, stage }) =>
    (filter === 'all' || stage.id === filter) &&
    [project.name, project.repo_url, project.purpose].some((value) => value?.toLocaleLowerCase().includes(search))
  ).sort((a, b) => sort === 'storage'
    ? (b.project.storage_bytes ?? -1) - (a.project.storage_bytes ?? -1)
    : Date.parse(b.project.created_at) - Date.parse(a.project.created_at));

  return (
    <div className="space-y-6">
      <header className="flex flex-wrap items-end justify-between gap-4 border-b border-atlas-mist pb-5">
        <div>
          <h1 className="text-5xl leading-none">Proyectos de la plataforma</h1>
          <p className="mt-2 text-sm text-atlas-muted">Supervisa el despliegue, el propósito y el almacenamiento de los proyectos registrados.</p>
        </div>
        <Link to="/admin" className="rounded-lg border border-atlas-mist px-4 py-2 text-sm hover:bg-atlas-mist">Ver clúster</Link>
      </header>
      {error && <p role="alert" className="text-sm text-atlas-red">{error} <button type="button" className="underline" onClick={() => void refresh(true)}>Reintentar</button></p>}
      <section aria-label="Inventario de proyectos" aria-busy={loading} className="space-y-4">
        <div className="grid gap-3 sm:grid-cols-[minmax(0,1fr)_auto_auto]">
          <label className="relative min-w-0">
            <span className="sr-only">Buscar proyecto</span>
            <IconSearch size={17} aria-hidden="true" className="absolute left-3 top-1/2 -translate-y-1/2 text-atlas-muted" />
            <input className={controlClassName + ' pl-9'} value={query} onChange={(event) => setQuery(event.target.value)} placeholder="Buscar por nombre, repositorio o propósito" />
          </label>
          <select aria-label="Filtrar por estado" value={filter} onChange={(event) => setFilter(event.target.value)} className={selectControlClassName}>
            <option value="all">Todos los estados</option>
            {projectStages.map(({ id, label }) => <option key={id} value={id}>{label}</option>)}
          </select>
          <select aria-label="Ordenar proyectos" value={sort} onChange={(event) => setSort(event.target.value)} className={selectControlClassName}>
            <option value="recent">Más recientes</option>
            <option value="storage">Mayor almacenamiento</option>
          </select>
        </div>
        {loading ? <p role="status" className="text-sm text-atlas-muted">Cargando proyectos…</p> : visible.length ? (
          <div className="rounded-xl border border-atlas-mist">
            <div aria-hidden="true" className="hidden grid-cols-[minmax(0,1.25fr)_minmax(0,1fr)_10rem_7.5rem_7rem] gap-4 rounded-t-xl bg-slate-50 px-4 py-3 text-xs font-semibold text-atlas-muted xl:grid">
              <span>Proyecto</span><span>Propósito</span><span>Estado</span><span>Almacenamiento</span><span>Acciones</span>
            </div>
            <ul className="divide-y divide-atlas-mist">
              {visible.map(({ project, stage, url }) => (
                <li key={project.id} className="grid items-start gap-x-4 gap-y-2 px-4 py-4 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto] xl:grid-cols-[minmax(0,1.25fr)_minmax(0,1fr)_10rem_7.5rem_7rem]">
                  <div className="min-w-0">
                    <Link to={`/projects/${project.id}`} className="break-words font-semibold hover:text-atlas-red hover:underline">{project.name}</Link>
                    <p className="mt-1 break-all text-xs text-atlas-muted">{project.repo_url.replace('https://github.com/', '')} · {project.branch}</p>
                    {url && <a href={url.href} target="_blank" rel="noreferrer" className="mt-1 inline-flex items-center gap-1 break-all text-xs text-atlas-red hover:underline">
                      {stage.id === 'available' ? url.host : 'Última URL verificada'} <IconArrowUpRight size={13} aria-hidden="true" className="shrink-0" />
                    </a>}
                  </div>
                  <p className="break-words text-sm text-atlas-muted">{project.purpose || 'Sin propósito registrado'}</p>
                  <span className={`w-fit rounded-full px-2.5 py-1 text-xs font-semibold ${stage.badge}`}>{stage.label}</span>
                  <p className="text-sm tabular-nums text-atlas-muted"><span className="xl:sr-only">Almacenamiento: </span>{formatStorage(project.storage_bytes)}</p>
                  <button type="button" aria-label={`Eliminar ${project.name}`} onClick={() => setRemoving(project)}
                    className="inline-flex w-fit items-center gap-1.5 rounded-md border border-red-200 px-2.5 py-1.5 text-xs text-atlas-red hover:bg-red-50">
                    <IconTrash size={15} aria-hidden="true" /> Eliminar
                  </button>
                </li>
              ))}
            </ul>
          </div>
        ) : !error && <p className="rounded-xl border border-dashed border-atlas-mist p-8 text-center text-sm text-atlas-muted">No se encontraron proyectos con estos filtros.</p>}
        {!loading && <p role="status" className="text-xs text-atlas-muted">Mostrando {visible.length} de {projects.length} proyectos</p>}
      </section>
      {removing && <ProjectRemovalDialog admin project={removing} onClose={() => setRemoving(null)} onResolved={(_, message) => {
        setRemoving(null);
        showToast(message);
        void refresh(true);
      }} />}
    </div>
  );
}
