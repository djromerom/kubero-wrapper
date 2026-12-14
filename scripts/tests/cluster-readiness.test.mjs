import { test } from 'node:test';
import assert from 'node:assert/strict';
import { waitForClusterRead } from '../cluster-readiness.mjs';

test('espera un API temporalmente indisponible y conserva el resultado de la lectura', async () => {
  let attempts = 0, warnings = 0;
  const operator = { metadata: { name: 'kubero-operator-controller-manager' } };
  const result = await waitForClusterRead(async () => {
    if (++attempts < 3) throw new Error('Error from server (ServiceUnavailable): the server is currently unable to handle the request');
    return operator;
  }, {
    warn: () => warnings++,
    waitFor: async (check, options) => {
      assert.equal(options.timeout, 120_000);
      assert.equal(await check(), false);
      assert.equal(await check(), false);
      return check();
    },
  });
  assert.equal(result, operator);
  assert.equal(warnings, 1);
});

test('no reintenta errores de permisos ni recursos inexistentes', async () => {
  for (const message of ['Error from server (Forbidden)', 'Error from server (NotFound)']) {
    const failure = new Error(message);
    await assert.rejects(waitForClusterRead(async () => { throw failure; }, {
      waitFor: check => check(),
    }), error => error === failure);
  }
});

test('termina con diagnóstico cuando el API no se recupera', async () => {
  await assert.rejects(waitForClusterRead(async () => { throw new Error('ServiceUnavailable'); }, {
    warn: () => {},
    waitFor: async (check, options) => {
      assert.equal(await check(), false);
      throw new Error(options.message);
    },
  }), /El API de K3s no estuvo disponible a tiempo/);
});
