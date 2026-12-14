import { IconAlertTriangle, IconArrowUpRight } from '@tabler/icons-react';
import { useEffect, useId, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import { appUrl, developerStage, developerStages, projectMessage } from './projectStages';
import type { ProjectWithDeployment } from './useProjects';

export default function ProjectCard({ project }: { project: ProjectWithDeployment }) {
  const url = appUrl(project, project.deploymentStatus);
  const stage = developerStages.find(({ id }) => id === developerStage(project, project.deploymentStatus))!;
  const message = stage.id === 'attention'
    ? projectMessage(project, project.deploymentStatus) ?? 'Abre el proyecto para consultar el estado.'
    : null;
  const tooltipId = useId();
  const statusRow = useRef<HTMLDivElement>(null);
  const [tooltipOpen, setTooltipOpen] = useState(false);

  useEffect(() => {
    if (!tooltipOpen || !message) return;
    const row = statusRow.current;
    function dismissOutside(event: PointerEvent) {
      if (event.target instanceof Node && !row?.contains(event.target)) setTooltipOpen(false);
    }
    function dismissOnEscape(event: KeyboardEvent) {
      if (event.key === 'Escape') setTooltipOpen(false);
    }
    document.addEventListener('pointerdown', dismissOutside);
    document.addEventListener('keydown', dismissOnEscape);
    return () => {
      document.removeEventListener('pointerdown', dismissOutside);
      document.removeEventListener('keydown', dismissOnEscape);
    };
  }, [tooltipOpen, message]);

  return (
    <article className="relative flex min-w-0 flex-col rounded-2xl border border-atlas-mist bg-white p-5 transition hover:border-atlas-red/50">
      <div ref={statusRow} className="relative mb-4 flex h-6 items-center gap-1.5"
        onPointerLeave={(event) => {
          if (event.pointerType !== 'touch' && !event.currentTarget.querySelector('button:focus-visible')) {
            setTooltipOpen(false);
          }
        }}>
        <span className={`rounded-full px-2.5 py-1 text-xs font-semibold ${stage.badge}`}>{stage.label}</span>
        {message && (
          <>
            <button type="button"
              aria-label={`Ver motivo de atención de ${project.name}`}
              aria-describedby={tooltipId}
              onPointerEnter={(event) => { if (event.pointerType !== 'touch') setTooltipOpen(true); }}
              onFocus={() => setTooltipOpen(true)}
              onBlur={() => setTooltipOpen(false)}
              onClick={() => setTooltipOpen(true)}
              className="relative z-10 inline-grid size-7 shrink-0 place-items-center rounded-md text-amber-800 hover:bg-amber-50">
              <IconAlertTriangle size={18} aria-hidden="true" />
            </button>
            <div id={tooltipId} role="tooltip" hidden={!tooltipOpen} className="absolute inset-x-0 top-full z-20 max-w-xs pt-2">
              <p className="rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-sm text-amber-950 shadow-md">{message}</p>
            </div>
          </>
        )}
      </div>
      <h3 className="text-2xl leading-tight">
        <Link to={`/projects/${project.id}`} title={project.name} className="after:absolute after:inset-0 after:rounded-2xl hover:text-atlas-red">
          <span className="block truncate">{project.name}</span>
        </Link>
      </h3>
      {url ? (
        <a href={url.href} target="_blank" rel="noreferrer" className="relative z-10 mt-0.5 inline-flex w-fit items-center gap-1 break-all text-sm text-atlas-red hover:underline">
          {stage.id === 'available' ? url.host : 'Última URL verificada'} <IconArrowUpRight size={15} aria-hidden="true" />
        </a>
      ) : <p className="mt-0.5 text-sm text-atlas-muted">Sin enlace</p>}
    </article>
  );
}
