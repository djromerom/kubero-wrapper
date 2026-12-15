import type { ProjectWithDeployment } from './useProjects';
import { developerStage, developerStages, type DeveloperStageId } from './projectStages';

export default function ProjectProgress({ projects, loading, selectedStage, onSelectStage }: {
  projects: ProjectWithDeployment[];
  loading: boolean;
  selectedStage: DeveloperStageId | null;
  onSelectStage: (stage: DeveloperStageId) => void;
}) {
  const counts = new Map<DeveloperStageId, number>();
  for (const project of projects) {
    const id = developerStage(project, project.deploymentStatus);
    counts.set(id, (counts.get(id) ?? 0) + 1);
  }

  return (
    <ul aria-label="Proyectos por etapa" className="grid grid-cols-1 gap-2 sm:grid-cols-3 lg:grid-cols-6">
      {developerStages.map((stage) => (
        <li key={stage.id}>
          <button type="button" disabled={loading} aria-pressed={selectedStage === stage.id}
            aria-controls="filtered-projects" aria-label={`Filtrar proyectos: ${stage.label}`}
            onClick={() => onSelectStage(stage.id)}
            className={`flex h-full w-full items-center justify-between gap-2 rounded-full border px-3 py-3 transition hover:border-current sm:px-4 ${stage.badge} ${selectedStage === stage.id ? 'border-current ring-1 ring-current' : 'border-current/15'}`}>
            <span className="shrink-0 text-xl font-semibold tabular-nums">{loading ? '—' : counts.get(stage.id) ?? 0}</span>
            <span className={`min-w-0 rounded-full px-2 py-1 text-center text-xs font-semibold leading-tight ${stage.badge}`}>
              {stage.label}
            </span>
          </button>
        </li>
      ))}
    </ul>
  );
}
