import { poll } from './runtime.mjs';

// Retry reads only: a temporary API outage must not replay cluster mutations.
export async function waitForClusterRead(read, { waitFor = poll, warn = console.warn } = {}) {
  let notified = false;
  return waitFor(async () => {
    try {
      return { value: await read() };
    } catch (error) {
      const output = [error.message, error.stderr].filter(Boolean).join('\n');
      if (!/ServiceUnavailable|the server is currently unable to handle the request|connection refused|Unable to connect to the server.*(?:EOF|timed out)|TLS handshake timeout|context deadline exceeded/i.test(output)) throw error;
      if (!notified) {
        warn('El API de K3s todavía no está disponible. Esperando antes de continuar…');
        notified = true;
      }
      return false;
    }
  }, {
    timeout: 120_000,
    interval: 2000,
    message: 'El API de K3s no estuvo disponible a tiempo. Revisa docker logs --tail 100 k3d-atlas-server-0.',
  }).then(result => result.value);
}
