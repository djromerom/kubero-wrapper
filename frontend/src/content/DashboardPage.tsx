import { useState } from 'react';
import { useNavigate } from 'react-router-dom';
import { IconPlus } from '@tabler/icons-react';
import { api, type GithubRepository, type Project } from '../api';
import { useToast } from '../shared/ToastProvider';
import CreateProjectModal from './CreateProjectModal';
import ProjectCard from './ProjectCard';
import ProjectProgress from './ProjectProgress';
import { developerStage, developerStages, type DeveloperStageId } from './projectStages';
import { useProjects } from './useProjects';

const githubLinkNotice = 'Vincula tu cuenta desde Perfil > GitHub para poder registrar un proyecto.';

export default function DashboardPage() {
  const navigate = useNavigate();
  const showToast = useToast();
  const { projects, loading, error, refresh } = useProjects();
  const [repositories, setRepositories] = useState<GithubRepository[] | null>(null);
  const [checkingGithub, setCheckingGithub] = useState(false);
  const [githubMessage, setGithubMessage] = useState('');
  const [selectedStage, setSelectedStage] = useState<DeveloperStageId | null>(null);

  const visible = selectedStage
    ? projects.filter((project) => developerStage(project, project.deploymentStatus) === selectedStage)
    : projects;
  const title = developerStages.find(({ id }) => id === selectedStage)?.label ?? 'Todos los proyectos';

  async function start() {
    setGithubMessage('');
    setCheckingGithub(true);
    try {
      const { linked } = await api.githubStatus();
      if (!linked) {
        showToast(githubLinkNotice);
        return;
      }
      const { repositories: available } = await api.listGithubRepositories();
      if (available.length) setRepositories(available);
      else setGithubMessage('GitHub no devolvió repositorios autorizados para Atlas.');
    } catch (cause) {
      if ((cause as { status?: number }).status === 401) showToast(githubLinkNotice);
      else setGithubMessage('No se pudo consultar GitHub. Vuelve a intentarlo.');
    } finally {
      setCheckingGithub(false);
    }
  }

  function created(project: Project) {
    setRepositories(null);
    showToast('Proyecto registrado. Sigue el despliegue aquí.');
    navigate(`/projects/${project.id}`);
  }

  return (
    <div className="space-y-7">
      <header className="flex flex-wrap items-end justify-between gap-4">
        <div>
          <h1 className="text-5xl leading-none">Mis proyectos</h1>
          <p className="mt-2 text-sm text-atlas-muted">Registra un repositorio de GitHub y sigue su despliegue desde aquí.</p>
        </div>
        <button type="button" disabled={checkingGithub} onClick={() => void start()}
          className="inline-flex items-center gap-2 rounded-full bg-atlas-red px-4 py-2.5 text-sm font-semibold text-white hover:bg-atlas-ink disabled:opacity-50">
          <IconPlus size={18} aria-hidden="true" /> Nuevo proyecto
        </button>
      </header>
      {githubMessage && <p role="alert" className="text-sm text-atlas-red">{githubMessage}</p>}
      {error && <p role="alert" className="text-sm text-atlas-red">{error} <button type="button" onClick={() => void refresh(true)} className="underline">Reintentar</button></p>}
      <ProjectProgress projects={projects} loading={loading} selectedStage={selectedStage}
        onSelectStage={(stage) => setSelectedStage((current) => current === stage ? null : stage)} />
      <section id="filtered-projects" aria-labelledby="projects-heading" aria-busy={loading} className="space-y-4">
        <div className="flex items-center justify-between gap-3">
          <h2 id="projects-heading" className="text-2xl">{title}</h2>
          {selectedStage && <button type="button" onClick={() => setSelectedStage(null)} className="text-sm text-atlas-red hover:underline">Ver todos</button>}
        </div>
        {loading ? <p role="status" className="text-sm text-atlas-muted">Cargando proyectos…</p> : (
          visible.length ? <div className="grid items-start gap-4 sm:grid-cols-2 lg:grid-cols-3">{visible.map((project) => <ProjectCard key={project.id} project={project} />)}</div>
            : !error && <p className="rounded-xl border border-dashed border-atlas-mist p-8 text-center text-sm text-atlas-muted">
              {selectedStage ? 'No hay proyectos en esta etapa.' : 'Aún no tienes proyectos. Registra un repositorio para empezar.'}
            </p>
        )}
      </section>
      {repositories && <CreateProjectModal repositories={repositories} onClose={() => setRepositories(null)} onCreated={created} />}
    </div>
  );
}
