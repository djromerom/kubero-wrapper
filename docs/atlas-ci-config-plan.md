# atlas-ci-config: plan e implementación por fases

Decisión vigente (2026-11-20): crate Rust independiente en
`services/atlas-ci-config`, dentro de `kubero-wrapper`. Binario, lockfile y
contenedor propios; no se añade un módulo al backend ni un workspace Cargo que
obligue a reorganizarlo. Se reutilizan Axum/Tokio, Reqwest, Serde, Chrono, UUID,
SHA-256 y las dependencias `ring`/Base64 ya presentes en su ecosistema.

## Fase 1 — Compatibilidad y firmas

- Verificador del perfil HTTP que realmente emite Woodpecker **v3.18.0**:
  RFC 9421, Ed25519, `Signature-Input`, `Signature`, `Content-Digest` SHA-256.
- El cliente upstream usa `httpsign v0.5.2`, etiqueta
  `woodpecker-ci-extensions`, componentes `@request-target` y `content-digest`,
  parámetros `created` y `alg="ed25519"`. No envía `keyid` ni nonce por defecto.
- Sólo se admite `POST /ciconfig`, sin query o reescritura de ruta. Se valida la
  clave PEM SPKI Ed25519 montada por el operador. Nada de descubrimiento de clave
  o destino a partir del payload. Firmas ambiguas/duplicadas o perfiles diferentes
  se rechazan; no se pretende implementar un parser RFC genérico.
- Antigüedad estrictamente menor de 30 segundos y tolerancia futura de 2 segundos;
  mantener relojes sincronizados. El cuerpo original se verifica antes de JSON.
- Fixture independiente producido por el mismo firmante Go upstream, con una
  semilla pública de prueba. El servicio y sus pruebas normales son Rust; Go
  sólo regenera el vector de interoperabilidad, nunca es una dependencia runtime.

La referencia anterior a draft-cavage era incompatible con el código de 3.18.
Se corrige documentación, sin cambiar la API v2 ni el backend.

## Fase 2 — Contrato v2 e identidad

- Consultar sólo `GET /api/internal/ci/runs/{uuid}/authorization?purpose=configuration`
  en el origen HTTPS configurado. Token externo exclusivo de configuración,
  timeout total 3 segundos, respuesta máxima 64 KiB, sin redirects/proxies del
  entorno ni caché. Cada reintento vuelve a consultar el Wrapper.
- El Wrapper conserva propiedad, permisos GitHub, estados y decisiones de
  autorización. La extensión compara dos declaraciones autenticadas: petición
  Woodpecker y respuesta v2. No consulta DB ni duplica su máquina de estados.
  Las futuras políticas de cuotas también corresponderán al Wrapper.
- Vincular UUID del mensaje, repo ID/URL/nombre, autor, SHA, rama, evento, mensaje,
  origen Woodpecker, plataforma, destino/tag y expiración. IDs nulos en v2 son
  válidos durante la configuración inicial; cuando existen deben coincidir.
- 401 por firma inválida, 400 por JSON inválido, 403 por rechazo/identidad, 503
  por fallo remoto. Nunca devolver 204 o YAML del repositorio como fallback.

## Fase 3 — Pipeline administrado y publicación separada

- Generar una sola configuración `atlas-managed.yaml`, con imágenes administradas
  fijadas por digest, plataforma Linux ARM64, clone automático desactivado,
  checkout del SHA autorizado y verificación de HEAD.
- BuildKit rootless exporta OCI; sin socket Docker, `privileged`, credenciales NAS,
  token de autorización o token de publicación en el YAML.
- Primera plantilla para piloto público con Dockerfile. Si existe Compose se
  rechaza explícitamente antes de usar Dockerfile. No se degrada silenciosamente
  la prioridad Compose; el mapeo de múltiples servicios/imágenes sigue pendiente.
- `configuration`, `netrc` y variables arbitrarias de la petición no se propagan.
  Repositorios privados requieren definir un checkout administrado con acceso
  temporal aislado; este servicio no copia tokens GitHub del payload a un build.
- Último paso `publication-not-configured` termina con código 78. Es intencional:
  todavía no existe un publicador protegido y el pipeline no debe aparentar una
  publicación satisfactoria. No hay flag que convierta este paso en éxito.

## Fase 4 — Pruebas y empaquetado

- Matriz de firmas, cuerpo/ruta/header alterados, duplicados, timestamp, clave,
  versión/propósito, identidad, expiración e IDs pendientes/contradictorios.
- Flujo HTTP con Wrapper simulado: firma → autorización v2 → YAML administrado;
  revalidación de solicitudes repetidas y rechazo después de revocar autorización.
- Fallos 401/403/404/409, 429/5xx, redirect, timeout, JSON inválido y exceso de
  tamaño. No filtrar cuerpos de error, claves, tokens o `netrc`.
- Preflight `--check-config` carga archivos externos y CA, sin HTTP ni DB.
- Dockerfile propio con usuario sin privilegios. No se añade al Compose principal,
  no se crean manifiestos K3s/Helm ni se registra la extensión en Woodpecker.

## Fase posterior — Publicador protegido y aceptación real

El publicador sigue fuera de este servicio y de esta entrega. Hay que definir
transporte autenticado, procedencia del OCI y vinculación confiable
run/repo/pipeline/SHA/digest; serializar publicación por run, rechazar sobrescrituras
y consultar `purpose=publication` con **su propio token**. Sólo entonces sustituir
el paso de bloqueo por una integración administrada que espere confirmación.

Antes de habilitar modo exclusivo: validar firma y proxy con Woodpecker 3.18,
permisos para modificar extensiones, aislamiento real del builder/publicador,
rootless ARM64, ownership del workspace, checkout privado si aplica y destino NAS.
El perfil firmado upstream no cubre método ni host: la ruta acepta sólo POST,
el servicio debe quedar accesible exclusivamente al servidor confiable y su clave
debe vincularse al origen configurado. El proxy debe preservar ruta, cuerpo y
cabeceras firmadas; no se confía en `X-Forwarded-*`.

La frescura limita replay; no existe nonce de un solo uso en el perfil upstream.
Una repetición idéntica dentro de la ventana vuelve a autorizarse y produce sólo
configuración, sin crear pipelines ni publicar. No se afirma protección global
de un solo uso; la idempotencia del POST y la publicación pertenecen a sus dueños.

`WOODPECKER_CONFIG_EXTENSION_EXCLUSIVE` permanece deshabilitado; no se configura
un endpoint productivo. `ATLAS_CI_ENABLED` y `ATLAS_CI_CENTRAL_READY` no se activan.
No se ejecutan builds de proyectos, push OCI, despliegues K3s ni commits.

Fuentes versionadas:

- [Cliente HTTP 3.18](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/services/utils/http.go)
- [Configuration Extension 3.18](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/services/config/http.go)
- [Dependencias 3.18](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/go.mod)
- [httpsign 0.5.2](https://github.com/yaronf/httpsign/tree/v0.5.2)

## Cierre de las fases implementadas — 2026-11-23

Fases 1–4 implementadas en el servicio Rust, con lockfile propio y sin cambios al
backend. Pasaron 13 pruebas Rust, el vector del firmante upstream, el lint estricto
del YAML con el CLI oficial 3.18 y el preflight del contenedor final sin privilegios
y sin red. El validador oficial confirmó `skip_clone`, `pull` booleano y selección
de agente mediante `labels.platform`; no se usa la sintaxis antigua de Drone.

La validación demuestra protocolo, contrato, generación y empaquetado. No demuestra
build ARM64 real, aislamiento del agente, acceso privado al código ni publicación
OCI: la fase posterior permanece pendiente y bloqueada por el paso final 78.
No se hicieron commits ni cambios de configuración de infraestructura.
