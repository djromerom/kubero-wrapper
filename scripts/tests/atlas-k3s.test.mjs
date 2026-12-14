import test from 'node:test';
import assert from 'node:assert/strict';
import { readManifests, validate } from '../validate-atlas-k3s.mjs';

test('manifiestos coherentes y limitados a Atlas con referencias externas de secretos', () => {
  assert.equal(validate(readManifests(), { allowPlaceholders: true }), 20);
});
test('no permite aplicar la propuesta con destinos sin resolver', () => {
  assert.throws(() => validate(readManifests()), /Placeholder/);
});

test('el Secret de Kubero no sustituye credenciales de GitHub, PostgreSQL, Redis ni de sesión Atlas', () => {
  const resources = readManifests();
  const backend = resources.find(r => r.kind === 'Deployment' && r.metadata.name === 'backend');
  const env = backend.spec.template.spec.containers[0].env;
  for (const key of ['DATABASE_URL', 'REDIS_URL', 'JWT_SECRET', 'GITHUB_CLIENT_SECRET']) {
    const ref = key === 'GITHUB_CLIENT_SECRET'
      ? {name: 'atlas-github', key, optional: true}
      : {name: 'atlas-backend', key};
    assert.deepEqual(env.filter(e => e.name === key), [{name:key, valueFrom:{secretKeyRef:ref}}]);
  }
  env.find(e => e.name === 'KUBERO_PASSWORD').valueFrom.secretKeyRef.name = 'atlas-backend';
  assert.throws(() => validate(resources, {allowPlaceholders:true}), /Referencia incorrecta para KUBERO_PASSWORD/);
});
for (const flag of ['ATLAS_CI_ENABLED', 'ATLAS_CI_CENTRAL_READY', 'ATLAS_CD_ENABLED']) {
  test(`rechaza ${flag} activado`, () => {
    const resources = readManifests();
    resources.find(r => r.kind === 'ConfigMap' && r.metadata.name === 'atlas-backend').data[flag] = 'true';
    assert.throws(() => validate(resources, { allowPlaceholders: true }));
  });
}
test('rechaza un segundo backend y actualizaciones con réplicas simultáneas', () => {
  for (const change of [r => r.spec.replicas = 2, r => r.spec.strategy.type = 'RollingUpdate']) {
    const resources = readManifests();
    change(resources.find(r => r.kind === 'Deployment' && r.metadata.name === 'backend'));
    assert.throws(() => validate(resources, { allowPlaceholders: true }));
  }
});
test('rechaza secretos inline, otros namespaces y Services públicos', () => {
  for (const change of [
    r => r.push({kind:'Secret',metadata:{name:'unsafe',namespace:'atlas-wrapper'},stringData:{password:'unsafe'}}),
    r => r.find(x => x.kind === 'Deployment').metadata.namespace = 'woodpecker',
    r => r.find(x => x.kind === 'Service').spec.type = 'LoadBalancer',
    r => r.find(x => x.kind === 'StatefulSet').spec.template.spec.containers[0].env.push({name:'PASSWORD',value:'unsafe'}),
  ]) {
    const resources = readManifests();
    change(resources);
    assert.throws(() => validate(resources, { allowPlaceholders: true }));
  }
});
test('rechaza NetworkPolicy que abra el backend a cualquier origen', () => {
  const resources = readManifests();
  resources.find(r => r.kind === 'NetworkPolicy' && r.metadata.name === 'frontend-to-backend').spec.ingress[0].from = [{}];
  assert.throws(() => validate(resources, { allowPlaceholders: true }));
});
test('servicios seleccionan workloads existentes con el puerto correcto', () => {
  const resources = readManifests();
  const pods = resources.filter(r => ['Deployment','StatefulSet'].includes(r.kind));
  for (const service of resources.filter(r => r.kind === 'Service')) {
    const matches = pods.filter(r => Object.entries(service.spec.selector).every(([key, value]) => r.spec.template.metadata.labels[key] === value));
    assert.equal(matches.length, 1);
    const ports = matches[0].spec.template.spec.containers.flatMap(c => c.ports ?? []);
    for (const port of service.spec.ports) assert.ok(ports.some(p => p.name === port.targetPort && p.containerPort === port.port));
  }
});

test('infraestructura confirmada: local-path y peer Traefik con namespace AND etiqueta', () => {
  for (const change of [
    r => r.find(x => x.kind === 'StatefulSet').spec.volumeClaimTemplates[0].spec.storageClassName = 'other-storage',
    r => {
      const rule = r.find(x => x.kind === 'NetworkPolicy' && x.metadata.name === 'traefik-to-frontend').spec.ingress[0];
      const peer = rule.from[0];
      rule.from = [{namespaceSelector:peer.namespaceSelector}, {podSelector:peer.podSelector}];
    },
  ]) {
    const resources = readManifests();
    change(resources);
    assert.throws(() => validate(resources, { allowPlaceholders: true }));
  }
});

test('matriz de ingreso permite cada salto interno y rechaza otros orígenes y puertos', () => {
  const resources = readManifests();
  const policies = resources.filter(r => r.kind === 'NetworkPolicy');
  // Model only the matchLabels ingress subset used by these manifests.
  // This does not emulate CNI, hostNetwork, NAT or other installed policies.
  const matches = (selector, labels) => {
    assert.ok(!selector.matchExpressions);
    return Object.entries(selector.matchLabels ?? {}).every(([key,value]) => labels[key] === value);
  };
  const pod = (name, namespace = 'atlas-wrapper') => ({namespace, labels:{'app.kubernetes.io/name':name}});
  const workloads = resources.filter(r => ['Deployment','StatefulSet'].includes(r.kind));
  const destination = name => {
    const workload = workloads.find(r => r.metadata.name === name);
    return {namespace:workload.metadata.namespace, labels:workload.spec.template.metadata.labels};
  };
  function allowed(source, target, port, protocol = 'TCP') {
    const selected = policies.filter(p => p.metadata.namespace === target.namespace && matches(p.spec.podSelector,target.labels));
    assert.ok(selected.length, 'El destino debe quedar aislado por deny-inbound');
    return selected.some(p => (p.spec.ingress ?? []).some(rule =>
      rule.ports.some(entry => entry.port === port && (entry.protocol ?? 'TCP') === protocol) &&
      rule.from.some(peer =>
        (peer.namespaceSelector
          ? matches(peer.namespaceSelector, {'kubernetes.io/metadata.name':source.namespace})
          : source.namespace === p.metadata.namespace) &&
        (!peer.podSelector || matches(peer.podSelector,source.labels)))));
  }
  const traefik = pod('traefik','kube-system');
  for (const [source,target,port] of [
    [traefik,'frontend',80], [pod('atlas-frontend'),'backend',3000],
    [pod('atlas-backend'),'postgres',5432], [pod('atlas-backend'),'redis',6379],
  ]) {
    assert.equal(allowed(source,destination(target),port),true, `${source.labels['app.kubernetes.io/name']} → ${target}`);
    assert.equal(allowed(source,destination(target),port+1),false,'Otro puerto');
    assert.equal(allowed(source,destination(target),port,'UDP'),false,'Otro protocolo');
  }
  for (const [source,target,port] of [
    [pod('traefik'),'frontend',80], [pod('other','kube-system'),'frontend',80],
    [pod('traefik','woodpecker-students-canary'),'frontend',80],
    [pod('atlas-frontend','woodpecker'),'backend',3000],
    [pod('atlas-backend','woodpecker-students-canary'),'postgres',5432],
    [pod('atlas-backend','woodpecker'),'redis',6379],
    [traefik,'backend',3000], [pod('atlas-frontend'),'postgres',5432],
    [pod('atlas-frontend'),'redis',6379], [pod('unrelated'),'frontend',80],
  ]) assert.equal(allowed(source,destination(target),port),false, `${source.namespace}/${source.labels['app.kubernetes.io/name']} → ${target}`);
});

test('las políticas de Atlas no aíslan egress: DNS, GitHub y conexiones internas siguen disponibles', () => {
  for (const policy of readManifests().filter(r => r.kind === 'NetworkPolicy')) {
    assert.equal(policy.metadata.namespace,'atlas-wrapper');
    assert.deepEqual(policy.spec.policyTypes,['Ingress']);
    assert.equal(policy.spec.egress,undefined);
  }
});
