import { useState, useEffect, useCallback, useId, useRef, type KeyboardEvent } from 'react';
import { Link, useParams, useNavigate } from 'react-router-dom';
import { IconChevronLeft, IconExternalLink, IconTrash } from '@tabler/icons-react';
import { api, type Project, type CiRun, type DeploymentStatus } from '../api';
import { useAuth } from '../login/AuthContext';
import { useToast } from '../shared/ToastProvider';
import CiPanel from './CiPanel';
import DeploymentRetry from './DeploymentRetry';
import ProjectRemovalDialog from './ProjectRemovalDialog';
import BuildLogs from './BuildLogs';
import RuntimeLogs from './RuntimeLogs';
import { appUrl, developerStage, projectMessage, projectStage, projectStages } from './projectStages';

const projectTabs = [
  { id: 'information', label: 'Información' },
  { id: 'logs', label: 'Logs' },
  { id: 'settings', label: 'Configuración' },
] as const;
type ProjectTab = typeof projectTabs[number]['id'];

export default function ProjectDetailPage() {
  const { id } = useParams<{ id: string }>();
  const { isAdmin } = useAuth();
  const navigate = useNavigate();
  const showToast = useToast();
  const [project, setProject] = useState<Project | null>(null);
  const [runs, setRuns] = useState<CiRun[]>([]);
  const [deployment, setDeployment] = useState<DeploymentStatus>();
  const [deploymentError, setDeploymentError] = useState(false);
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(true);
  const [removing, setRemoving] = useState(false);
  const [activeTab, setActiveTab] = useState<ProjectTab>('information');
  const tabsId = useId();
  const generation = useRef({ id: 0 });
  const refreshing = useRef(false);

  const load = useCallback(async () => {
    if (!id || refreshing.current) return;
    refreshing.current = true;
    const navigation = generation.current;
    const current = navigation.id;
    try {
      const [p, ci, cd] = await Promise.allSettled([
        api.getProject(id), api.listCiRuns(id), api.getDeploymentStatus(id),
      ]);
      if (navigation.id !== current) return;
      if (p.status === 'rejected') {
        setError('No se pudo actualizar el proyecto. ' + p.reason.message);
        if (p.reason.status === 404) setProject(null);
        return;
      }
      setProject(p.value);
      setError(ci.status === 'rejected' ? 'No se pudo actualizar el historial de construcciones.' : '');
      if (ci.status === 'fulfilled') setRuns(ci.value);
      setDeployment(cd.status === 'fulfilled' ? cd.value : undefined);
      setDeploymentError(cd.status === 'rejected');
    } finally {
      if (navigation.id === current) {
        setLoading(false);
        refreshing.current = false;
      }
    }
  }, [id]);

  useEffect(() => {
    const navigation = generation.current;
    navigation.id++;
    refreshing.current = false;
    setLoading(true);
    setProject(null);
    setDeployment(undefined);
    setRuns([]);
    setRemoving(false);
    setActiveTab('information');
    void load();
    const refresh = () => { if (!document.hidden) void load(); };
    const timer = window.setInterval(refresh, 5000);
    document.addEventListener('visibilitychange', refresh);
    return () => {
      navigation.id++;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', refresh);
    };
  }, [load]);

  function navigateTabs(event: KeyboardEvent<HTMLDivElement>) {
    const currentIndex = projectTabs.findIndex(({ id: key }) => key === activeTab);
    const lastIndex = projectTabs.length - 1;
    let nextIndex: number;
    switch (event.key) {
      case 'ArrowLeft': nextIndex = currentIndex === 0 ? lastIndex : currentIndex - 1; break;
      case 'ArrowRight': nextIndex = currentIndex === lastIndex ? 0 : currentIndex + 1; break;
      case 'Home': nextIndex = 0; break;
      case 'End': nextIndex = lastIndex; break;
      default: return;
    }
    event.preventDefault();
    setActiveTab(projectTabs[nextIndex].id);
    event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="tab"]')[nextIndex].focus();
  }

  const back = isAdmin ? '/admin/projects' : '/projects';
  if (loading) return <p role="status" className="text-sm text-atlas-muted">Cargando proyecto…</p>;
  if (!project) return <p role="alert">{error || 'No se encontró el proyecto.'}</p>;

  const stageId = isAdmin ? projectStage(project, deployment) : developerStage(project, deployment);
  const stage = projectStages.find(({ id: key }) => key === stageId)!;
  const url = appUrl(project, deployment);
  const attempt = deployment?.deployment;
  const canRetryDeployment = isAdmin && project.ci_managed && !project.deletion_requested_at
    && deployment?.cd_enabled && deployment.cluster_configured
    && attempt && ['failed', 'blocked'].includes(attempt.status)
    && project.ci?.status === 'published' && attempt.ci_run_id === project.ci.id
    && attempt.image_digest && attempt.image_digest === project.ci.image_digest;
  const message = stage.id === 'attention' ? projectMessage(project, deployment, isAdmin) : null;
  let deployMessage = 'El despliegue se inicia automáticamente al terminar la construcción.';
  if (deploymentError) deployMessage = 'No se pudo consultar el estado del despliegue.';
  else if (stage.id === 'available') deployMessage = 'Atlas confirmó el acceso público a esta versión.';
  else if (stage.id === 'ready') deployMessage = 'La aplicación está en ejecución. Atlas seguirá intentando confirmar el acceso público.';
  else if (stage.id === 'attention') deployMessage = 'Consulta el motivo indicado en el estado del proyecto.';
  else if (deployment?.cd_enabled === false) deployMessage = 'El servicio de despliegue todavía no está habilitado.';
  else if (attempt) deployMessage = 'Atlas está desplegando esta versión.';
  if (isAdmin && attempt?.message) deployMessage = attempt.message;

  return (
    <div className="space-y-6">
      <Link to={back} className="inline-flex items-center gap-2 text-sm text-atlas-red hover:underline">
        <IconChevronLeft size={18} aria-hidden="true" /> {isAdmin ? 'Proyectos de la plataforma' : 'Mis proyectos'}
      </Link>
      <header className="flex items-start justify-between gap-3 rounded-2xl border border-atlas-mist bg-white p-5 sm:gap-4 sm:p-7">
        <div className="min-w-0 flex-1">
          <span className={`inline-block rounded-full px-2.5 py-1 text-xs font-semibold ${stage.badge}`}>{stage.label}</span>
          <h1 className="mt-3 break-words text-5xl leading-none">{project.name}</h1>
          <dl className="mt-3 flex flex-wrap gap-x-8 gap-y-2 text-sm">
            <div className="min-w-0">
              <dt className="text-xs text-atlas-muted">Repositorio</dt>
              <dd className="break-all">{project.repo_url.startsWith('https://github.com/')
                ? <a href={project.repo_url} target="_blank" rel="noreferrer" className="text-atlas-red hover:underline">{project.repo_url.slice('https://github.com/'.length)}</a>
                : project.repo_url}</dd>
            </div>
            <div className="min-w-0">
              <dt className="text-xs text-atlas-muted">Rama</dt>
              <dd className="break-all">{project.branch}</dd>
            </div>
          </dl>
          {project.purpose && <p className="mt-4 max-w-2xl break-words text-sm">{project.purpose}</p>}
        </div>
        {url && <a href={url.href} target="_blank" rel="noreferrer" title={url.host}
          aria-label={stage.id === 'available' ? 'Abrir aplicación' : 'Abrir última URL verificada'}
          className="inline-grid size-10 shrink-0 place-items-center rounded-lg text-black hover:opacity-70">
          <IconExternalLink size={23} stroke={1.8} aria-hidden="true" />
        </a>}
      </header>
      <div role="tablist" aria-label="Detalle del proyecto" onKeyDown={navigateTabs} className="flex gap-1 border-b border-atlas-mist sm:gap-3">
        {projectTabs.map(({ id: key, label }) => (
          <button key={key} id={`${tabsId}-tab-${key}`} type="button" role="tab"
            aria-selected={activeTab === key} aria-controls={`${tabsId}-panel-${key}`}
            tabIndex={activeTab === key ? 0 : -1} onClick={() => setActiveTab(key)}
            className="rounded-t-lg border-b-2 border-transparent px-2 py-3 text-sm font-semibold text-atlas-muted hover:text-atlas-ink aria-selected:border-atlas-red aria-selected:text-atlas-red sm:px-4">
            {label}
          </button>
        ))}
      </div>
      <section id={`${tabsId}-panel-information`} role="tabpanel" aria-labelledby={`${tabsId}-tab-information`} tabIndex={0}
        hidden={activeTab !== 'information'} className="space-y-4 rounded-xl">
        {activeTab === 'information' && <>
          {error && <p role="alert" className="text-sm text-atlas-red">{error} <button type="button" onClick={() => void load()} className="underline">Reintentar</button></p>}
          {message && (
            <aside className="rounded-xl border border-amber-200 bg-amber-50 p-4 text-amber-950">
              <h2 className="text-xl">Requiere atención</h2>
              <p className="mt-1 text-sm">{message}</p>
            </aside>
          )}
          <div className="grid items-start gap-4 lg:grid-cols-2">
            <CiPanel project={project} runs={runs} onRefresh={load} readOnly={isAdmin} />
            <section aria-labelledby="deployment-title" className="p-5">
              <h2 id="deployment-title" className="text-xl">{isAdmin ? 'Despliegue · Kubero y K3s' : 'Despliegue'}</h2>
              <p className="mt-3 text-sm text-atlas-muted">{deployMessage}</p>
              {attempt && (
                <dl className="mt-4 space-y-3 text-sm">
                  <div><dt className="font-medium">Intento</dt><dd>#{attempt.attempt}</dd></div>
                  {attempt.commit_sha && <div><dt className="font-medium">Commit</dt><dd className="break-all font-mono text-xs">{attempt.commit_sha}</dd></div>}
                  {isAdmin && attempt.image_digest && <div><dt className="font-medium">Digest</dt><dd className="break-all font-mono text-xs">{attempt.image_digest}</dd></div>}
                  <div><dt className="font-medium">Última actualización</dt><dd><time dateTime={attempt.updated_at}>{new Date(attempt.updated_at).toLocaleString('es-CO')}</time></dd></div>
                </dl>
              )}
              {canRetryDeployment && <DeploymentRetry key={`${attempt.ci_run_id}:${attempt.attempt}`} id={project.id} onAccepted={() => {
                showToast('Reintento de despliegue solicitado.');
                void load();
              }} />}
            </section>
          </div>
        </>}
      </section>
      <section id={`${tabsId}-panel-logs`} role="tabpanel" aria-labelledby={`${tabsId}-tab-logs`} tabIndex={0}
        hidden={activeTab !== 'logs'} className="space-y-3 rounded-xl">
        {activeTab === 'logs' && <>
          <BuildLogs key={project.id} id={project.id} />
          <RuntimeLogs key={`runtime-${project.id}`} id={project.id} />
        </>}
      </section>
      <section id={`${tabsId}-panel-settings`} role="tabpanel" aria-labelledby={`${tabsId}-tab-settings`} tabIndex={0} hidden={activeTab !== 'settings'}>
        {activeTab === 'settings' && <div className="flex flex-wrap items-center justify-between gap-4 rounded-xl border border-atlas-mist p-5">
          <div>
            <h2 className="text-xl">Administrar proyecto</h2>
            {project.deletion_requested_at && <p className="text-sm text-atlas-muted">Eliminación pendiente de confirmación.</p>}
          </div>
          <button type="button" onClick={() => setRemoving(true)} className="inline-flex items-center gap-2 rounded-full border border-red-200 px-3 py-2 text-sm text-atlas-red hover:bg-red-50">
            <IconTrash size={17} aria-hidden="true" /> Eliminar proyecto
          </button>
        </div>}
      </section>
      {removing && <ProjectRemovalDialog admin={isAdmin} project={project} onClose={() => setRemoving(false)} onResolved={(deleted, notification) => {
        setRemoving(false);
        showToast(notification);
        if (deleted) navigate(back);
        else void load();
      }} />}
    </div>
  );
}
