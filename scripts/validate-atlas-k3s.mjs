import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseAllDocuments } from 'yaml';

export const manifestDirectory = fileURLToPath(new URL('../deploy/k3s/atlas-wrapper/', import.meta.url));
export function readManifests(directory = manifestDirectory) {
  return readdirSync(directory).filter(name => name.endsWith('.yaml')).sort().flatMap(name =>
    parseAllDocuments(readFileSync(resolve(directory, name), 'utf8')).map(doc => {
      assert.equal(doc.errors.length, 0, `${name}: YAML inválido`);
      return doc.toJS();
    }));
}

export function validate(resources, { allowPlaceholders = false } = {}) {
  const find = (kind, name) => resources.find(r => r.kind === kind && r.metadata.name === name);
  const allowed = new Set(['Namespace', 'ServiceAccount', 'ConfigMap', 'Service', 'Deployment', 'StatefulSet', 'Ingress', 'NetworkPolicy']);
  const secrets = new Set(['atlas-backend', 'atlas-postgres', 'atlas-redis', 'atlas-github', 'atlas-registry-pull']);
  const seen = new Set();
  for (const r of resources) {
    assert.ok(allowed.has(r.kind), `Recurso fuera del alcance: ${r.kind}`);
    assert.equal(r.kind === 'Namespace' ? r.metadata.name : r.metadata.namespace, 'atlas-wrapper');
    const id = `${r.kind}/${r.metadata.name}`;
    assert.ok(!seen.has(id), `Recurso duplicado: ${id}`);
    seen.add(id);
    if (!allowPlaceholders) assert.doesNotMatch(JSON.stringify(r), /REPLACE_|example\.invalid/, `Placeholder: ${id}`);
    if (r.kind === 'ServiceAccount') assert.equal(r.automountServiceAccountToken, false);
    if (r.kind === 'Service') assert.ok(!r.spec.type || r.spec.type === 'ClusterIP');
    if (r.kind === 'Deployment' || r.kind === 'StatefulSet') {
      const p = r.spec.template.spec;
      assert.equal(p.automountServiceAccountToken, false);
      assert.ok(find('ServiceAccount', p.serviceAccountName));
      assert.equal(p.nodeSelector['kubernetes.io/arch'], 'arm64');
      assert.ok(!p.hostNetwork && !p.hostPID && !p.hostIPC);
      for (const c of p.containers) {
        if (!allowPlaceholders) assert.match(c.image, /@sha256:[a-f0-9]{64}$/, `Fijar digest: ${id}`);
        assert.equal(c.securityContext.allowPrivilegeEscalation, false);
        for (const source of c.envFrom ?? []) {
          assert.ok(source.configMapRef && find('ConfigMap', source.configMapRef.name));
        }
        for (const e of c.env ?? []) {
          if (e.valueFrom?.secretKeyRef?.name === 'atlas-kubero') {
            assert.equal(id, 'Deployment/backend');
            assert.equal(c.name, 'backend');
            assert.ok(['KUBERO_USERNAME', 'KUBERO_PASSWORD'].includes(e.name));
            continue;
          }
          if (e.valueFrom?.secretKeyRef) assert.ok(secrets.has(e.valueFrom.secretKeyRef.name));
          if (/PASSWORD|SECRET|DATABASE_URL|REDIS_URL/.test(e.name)) assert.ok(e.valueFrom?.secretKeyRef, `Secreto inline: ${e.name}`);
        }
      }
      for (const v of p.volumes ?? []) {
        assert.ok(!v.hostPath);
        if (v.emptyDir && p.securityContext?.runAsNonRoot) assert.ok(p.securityContext.fsGroup, 'Volumen temporal requiere acceso del usuario sin root');
        if (v.configMap) assert.ok(find('ConfigMap', v.configMap.name));
        if (v.secret) assert.ok(secrets.has(v.secret.secretName));
      }
    }
  }
  const backend = find('Deployment', 'backend');
  assert.equal(backend.spec.replicas, 1);
  assert.equal(backend.spec.strategy.type, 'Recreate');
  const c = backend.spec.template.spec.containers[0];
  const config = find('ConfigMap', 'atlas-backend').data;
  for (const key of ['KUBERO_USERNAME', 'KUBERO_PASSWORD']) {
    assert.ok(!(key in config) && !(`${key}_FILE` in config), `Usar Secret para ${key}`);
    assert.deepEqual(c.env.filter(e => e.name === key), [{
      name: key, valueFrom: {secretKeyRef: {name: 'atlas-kubero', key, optional: true}},
    }], `Referencia incorrecta para ${key}`);
  }
  for (const key of ['ATLAS_CI_ENABLED', 'ATLAS_CI_CENTRAL_READY', 'ATLAS_CD_ENABLED']) {
    assert.equal(config[key], 'false');
    assert.ok(!(c.env ?? []).some(e => e.name === key), `Override: ${key}`);
  }
  assert.equal(c.readinessProbe.httpGet.path, '/api/ready');
  assert.ok(c.readinessProbe.timeoutSeconds > 2);
  assert.equal(c.livenessProbe.httpGet.path, '/api/live');
  assert.equal(c.startupProbe.httpGet.path, '/api/live');
  assert.equal(find('StatefulSet', 'postgres').spec.persistentVolumeClaimRetentionPolicy.whenDeleted, 'Retain');
  assert.equal(find('StatefulSet', 'postgres').spec.persistentVolumeClaimRetentionPolicy.whenScaled, 'Retain');
  assert.equal(find('StatefulSet', 'postgres').spec.volumeClaimTemplates[0].spec.storageClassName, 'local-path');
  assert.deepEqual(find('NetworkPolicy', 'traefik-to-frontend').spec.ingress[0].from, [{
    namespaceSelector: {matchLabels: {'kubernetes.io/metadata.name': 'kube-system'}},
    podSelector: {matchLabels: {'app.kubernetes.io/name': 'traefik'}},
  }], 'Traefik requiere namespace y podSelector en el mismo peer (AND)');
  assert.equal(find('Ingress', 'atlas-wrapper').spec.rules[0].http.paths[0].backend.service.name, 'frontend');
  assert.deepEqual(find('NetworkPolicy', 'deny-inbound').spec.podSelector, {});
  for (const r of resources.filter(r => r.kind === 'NetworkPolicy')) {
    for (const rule of r.spec.ingress ?? []) {
      assert.ok(rule.from?.length && rule.ports?.length, 'Ingreso demasiado amplio');
      for (const peer of rule.from) assert.ok(peer.podSelector?.matchLabels && Object.keys(peer.podSelector.matchLabels).length);
    }
  }
  return resources.length;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const allowPlaceholders = args.includes('--allow-placeholders');
  const directory = args.find(arg => !arg.startsWith('--')) ?? manifestDirectory;
  const count = validate(readManifests(directory), { allowPlaceholders });
  console.log(`${count} recursos válidos localmente${allowPlaceholders ? '; placeholders permitidos, NO listos para aplicar' : '; pendiente validación del servidor'}.`);
}
