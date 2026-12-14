import { useState } from 'react';
import { api } from '../api';

export default function DeploymentRetry({ id, onAccepted }: { id: string; onAccepted: () => void }) {
  const [sending, setSending] = useState(false);
  const [accepted, setAccepted] = useState(false);
  const [error, setError] = useState('');

  async function retry() {
    if (sending || accepted) return;
    setSending(true);
    setError('');
    try {
      await api.retryDeployment(id);
      setAccepted(true);
      onAccepted();
    } catch (cause) {
      setError((cause as Error).message);
    } finally {
      setSending(false);
    }
  }

  return (
    <div className="mt-4 space-y-2">
      <button type="button" disabled={sending || accepted} onClick={() => void retry()}
        className="rounded-full border border-atlas-mist px-4 py-2 text-sm font-semibold hover:border-atlas-red disabled:opacity-60">
        {accepted ? 'Reintento solicitado' : sending ? 'Solicitando…' : 'Reintentar despliegue'}
      </button>
      {error && <p role="alert" className="text-sm text-atlas-red">{error}</p>}
    </div>
  );
}
