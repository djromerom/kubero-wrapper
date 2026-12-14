interface Props {
  status: string;
}

const colors: Record<string, string> = {
  adapting: 'bg-blue-100 text-blue-900',
  pending: 'bg-amber-100 text-amber-900',
  building: 'bg-blue-100 text-blue-900',
  running: 'bg-green-100 text-green-900',
  failed: 'bg-red-100 text-red-900',
  corrections: 'bg-amber-100 text-amber-900',
  ci_failed: 'bg-red-100 text-red-900',
  ci_succeeded: 'bg-emerald-50 text-emerald-800',
  ci_finishing: 'bg-blue-50 text-blue-800',
  approved: 'bg-green-100 text-green-900',
  deleted: 'bg-atlas-mist text-atlas-muted',
  deleting: 'bg-amber-100 text-amber-900',
};

export default function StatusBadge({ status }: Props) {
  return (
    <span className={`px-2 py-1 rounded-sm text-xs font-medium ${colors[status] || 'bg-atlas-mist text-atlas-muted'}`}>
      {(
        {
          adapting: 'En adaptación',
          pending: 'En cola',
          building: 'Construyendo y desplegando',
          corrections: 'Correcciones pendientes',
          retained: 'Retenido',
          recovery_pending: 'Recuperación pendiente',
          ci_queued: 'CI en cola',
          ci_blocked: 'CI pendiente de configuración',
          ci_submitting: 'Solicitando construcción',
          ci_submission_unknown: 'Confirmando solicitud CI',
          ci_pending: 'CI en espera',
          ci_running: 'Construyendo imagen',
          ci_verifying: 'Verificando publicación',
          ci_published: 'Imagen publicada',
          ci_succeeded: 'Construcción completada',
          ci_finishing: 'Finalizando construcción',
          ci_failed: 'CI fallido',
          ci_cancelled: 'CI cancelado',
          approved: 'En cola',
          passed: 'Superado',
          not_started: 'No iniciado',
          not_deployed: 'No desplegado',
          running: 'Desplegado',
          failed: 'Despliegue fallido',
          deleted: 'Eliminado',
          deleting: 'Eliminando',
        } as Record<string, string>
      )[status] || status}
    </span>
  );
}
