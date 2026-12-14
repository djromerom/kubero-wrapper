# Propuestas de admisión y routing canario

Plan: [woodpecker-pod-hardening-plan.md](../../woodpecker-pod-hardening-plan.md).
Sólo MAP/VAP v1 + PSA nativo; sin controlador externo. No aplicar recursivamente:
los fixtures contienen ataques y las imágenes son marcadores inválidos.

El operador confirmó instaladas las protecciones y satisfactorias las pruebas
de admisión en K3s. Los archivos 00–41 son referencia: no reinstalarlos. La
NetworkPolicy existente se llama `deny-all-canary`, distinta de la de 00.

Routing nuevo **sin desplegar**: 50 es entorno de referencia; 60 ConfigMap;
61 Deployment independiente con cero réplicas y Secret externo; 62 workflow
Woodpecker manual, no manifiesto Kubernetes. Sin credenciales NAS ni activación
de CI. Ver secuencia, matriz y rollback en el plan.

```powershell
node --test scripts/tests/woodpecker-routing.test.mjs scripts/tests/woodpecker-hardening-plan.test.mjs
node scripts/validate-woodpecker-canary-routing.mjs docs/proposals/woodpecker-hardening/62-routing-smoke.workflow.proposed.yaml
```

Resultado: **20 pruebas correctas**, más preflight del smoke. La matriz de 11
casos es un modelo local del scheduler 3.18.0, no una prueba real de Woodpecker.
Importante: un workflow del repo canario sin selector, o con selector vacío,
puede caer en ID 1 por su `repo=*`. El preflight revisa todos los YAML renderizados
que se le entregan; no intercepta la cola. El generador actual de atlas-ci-config
no añade la label canaria y no debe lanzarse por este circuito todavía.

## Reproducir

Requiere Docker e imagen pública Go 1.26 Alpine previamente descargada, fijada en
el script a `golang@sha256:ecb67f987aa1a57794c91d19ade7ae0209f2f0f5496aaef9e6ae85ddf92d02ab`.
Preparar dependencias públicas una vez, sin kubeconfig ni acceso al clúster:

```powershell
./docs/proposals/woodpecker-hardening/validate-offline.ps1 -Prepare
```

Repetir sin red (modo normal nunca descarga):

```powershell
./docs/proposals/woodpecker-hardening/validate-offline.ps1
node --test scripts/tests/woodpecker-hardening-plan.test.mjs
```

El módulo fija `k8s.io/apiserver v0.37.2` (Kubernetes 1.37.2), hashes en go.sum.
Es una prueba local, no un servicio Go ni cambio al backend/publicador Rust.
No monta kubeconfig, credenciales ni socket Docker. Caches en volúmenes locales
Docker `atlas-native-admission-modules-v0372` y `atlas-native-admission-build-v0372`;
evitan la lentitud de acceso a miles de archivos por mounts Windows/9p. Son caches
de pruebas, no servicios ni almacenamiento del clúster.

Usa compilador/evaluador CEL y JSONPatcher oficiales con ambiente 1.37. Comprueba
tokens/mounts retirados, proyección de nombre arbitrario, índices sin mounts,
workspace conservado, idempotencia, reinyección, guard, creador, UPDATE y PVC.
El fixture `woodpecker/atlas-ci-test` verifica exclusión, no ejecución real.

No inicia apiserver: no demuestra defaulting, conversión real de Pods, matching
completo del dispatcher, PSA/RBAC/CNI/CSI/kubelet ni cola de Woodpecker. Los tests
estructurales revisan alcance/bindings/resources/operations. Las validaciones
reales siguen como condiciones de paso en el plan; no es permiso de despliegue.

## Resultados

Validación local del **2026-11-25**, Linux/amd64 (Docker Desktop):

- Suite Kubernetes v0.37.2: **6 grupos, 40 subcasos, cero fallos**. Incluye
  comparación del objeto completo tras retirar volúmenes/mounts, idempotencia,
  nombres arbitrarios, índice de contenedor con mounts ausentes, rechazo de
  reinyección, creador no autorizado, UPDATE inseguro, PVC y casos de herencia.
- Node: **5 pruebas estructurales correctas**, sin fallos ni omisiones.
- Los fixtures fuera del canario se comparan sin cambios: no son una ejecución
  real de `atlas-ci-test` ni una prueba del scheduler Woodpecker.

El adaptador de pruebas usa el contexto de variables del dispatcher MAP y la
normalización JSON de Kubernetes al comparar entradas/resultados. Se corrigieron
problemas del ejecutor (montaje de fixtures, tipos/contexto y caché Windows);
el resultado anterior corresponde a la ejecución completa final, sin red.

La admisión real fue posteriormente confirmada por el operador. Quedan pendientes
routing efectivo, conectividad, PVC/local-path en el workflow y BuildKit ARM64
con Restricted. Esta sesión no aplicó manifiestos, contactó K3s ni hizo commits;
el estado instalado se recoge del inventario proporcionado, no de nuevas pruebas.
