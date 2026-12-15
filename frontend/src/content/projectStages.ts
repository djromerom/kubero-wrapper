import type { DeploymentStatus, Project } from '../api';

export const projectStages = [
  { id: 'queued', label: 'En cola', badge: 'bg-slate-100 text-slate-700' },
  { id: 'building', label: 'Construyendo', badge: 'bg-blue-50 text-blue-800' },
  { id: 'publishing', label: 'Imagen publicada', badge: 'bg-violet-50 text-violet-800' },
  { id: 'deploying', label: 'Desplegando', badge: 'bg-violet-50 text-violet-800' },
  { id: 'verifying', label: 'Verificando HTTPS', badge: 'bg-cyan-50 text-cyan-900' },
  { id: 'ready', label: 'Listo', badge: 'bg-cyan-50 text-cyan-900' },
  { id: 'available', label: 'Desplegado', badge: 'bg-emerald-50 text-emerald-800' },
  { id: 'attention', label: 'Requiere atención', badge: 'bg-amber-50 text-amber-900' },
] as const;

export type ProjectStageId = typeof projectStages[number]['id'];

export const developerStages = projectStages.filter(({ id }) => id !== 'publishing' && id !== 'verifying');
export type DeveloperStageId = typeof developerStages[number]['id'];

export function appUrl(project: Project, status?: DeploymentStatus) {
  if (project.deletion_requested_at || ['deleted', 'retained'].includes(project.status)) return null;
  const domain = status?.domain || project.domain;
  if (!domain || (!project.ci_managed && status?.deployment?.status !== 'available')) return null;
  try {
    const url = new URL(domain.includes('://') ? domain : 'https://' + domain);
    return url.protocol === 'https:' && !url.username && !url.password ? url : null;
  } catch {
    return null;
  }
}

export function projectStage(project: Project, status?: DeploymentStatus): ProjectStageId {
  if (project.deletion_requested_at) return 'attention';
  const run = project.ci;
  const deployment = status?.deployment;
  if (deployment && (!run || !deployment.ci_run_id || deployment.ci_run_id === run.id)) {
    switch (deployment.status) {
      case 'queued':
      case 'applying': return 'deploying';
      case 'verifying': return 'verifying';
      case 'ready': return 'ready';
      case 'available': return appUrl(project, status) ? 'available' : 'attention';
      case 'failed':
      case 'blocked': return 'attention';
    }
  }

  switch (run?.status) {
    case 'published': return 'publishing';
    case 'verifying':
    case 'running': return 'building';
    case 'blocked':
    case 'failed':
    case 'cancelled':
    case 'submission_unknown': return 'attention';
  }
  return ['failed', 'corrections', 'retained', 'running'].includes(project.status) ? 'attention' : 'queued';
}

export function developerStage(project: Project, status?: DeploymentStatus): DeveloperStageId {
  const stage = projectStage(project, status);
  return stage === 'publishing' || stage === 'verifying' ? 'deploying' : stage;
}

export function projectMessage(project: Project, status?: DeploymentStatus, showDiagnostics = false): string | null {
  if (project.deletion_requested_at) return project.deletion_error || 'Eliminación pendiente de confirmación.';
  const deployment = status?.deployment;
  if (deployment && (!project.ci || !deployment.ci_run_id || deployment.ci_run_id === project.ci.id)) {
    if (showDiagnostics) return deployment.message ?? null;
    return 'Atlas no pudo dejar disponible esta versión. El administrador puede revisar el despliegue.';
  }
  if (project.ci?.message) return project.ci.message;
  if (project.status === 'corrections') return project.review_note || 'Consulta los requisitos del proyecto.';
  if (project.status === 'running') return 'Atlas aún no ha confirmado que la aplicación esté disponible.';
  return null;
}
