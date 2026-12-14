# atlas-ci-config

Servicio Rust independiente de Configuration Extension para Woodpecker 3.18,
dentro del repositorio Atlas Wrapper. Consume el [contrato v2](../../docs/ci-integration.md)
sin modificar ni importar el backend. [Plan por fases](../../docs/atlas-ci-config-plan.md).

## Estado

Implementados verificación de firma, cliente v2, comparación de identidad y
generación de pipeline administrado. **Publicación deliberadamente bloqueada**:
el último paso falla hasta integrar el futuro publicador separado. La plantilla
no se ha ejecutado en un agente ARM64; requiere validar aislamiento, workspace,
kernel/rootless e imágenes administradas antes de habilitar infraestructura.
Ni la extensión ni el modo exclusivo se activan al compilar este directorio.

## Configuración

Usar las variables de `.env.example` como referencia; el proceso no carga `.env`
automáticamente. El operador suministra archivos fuera del repositorio:

| Variable | Contrato |
|---|---|
| `ATLAS_WRAPPER_URL` | Origen HTTPS del Wrapper, sin `/api`, credenciales, query o fragmento |
| `WOODPECKER_URL` | Origen HTTPS esperado en la autorización v2 |
| `WOODPECKER_PUBLIC_KEY_FILE` | Clave pública Ed25519 SPKI PEM, obtenida por un canal confiable del endpoint `/api/signature/public-key` |
| `ATLAS_CI_AUTHORIZATION_TOKEN_FILE` | Sólo token de **configuración**; mínimo 32 caracteres ASCII visibles; máximo 64 KiB |
| `ATLAS_WRAPPER_CA_FILE` | CA PEM adicional opcional; no desactiva verificación TLS/hostname |
| `ATLAS_CI_CHECKOUT_IMAGE` | Imagen administrada ARM64 con shell/Git, fijada por `@sha256:…` |
| `ATLAS_CI_BUILDKIT_IMAGE` | Imagen BuildKit rootless ARM64 con shell y `buildctl-daemonless.sh`, fijada por digest |
| `ATLAS_CI_CONFIG_LISTEN` | Dirección de escucha, por defecto `0.0.0.0:8081` |

Ninguna credencial del Registry, token de publicación, PAT Woodpecker o conexión
PostgreSQL es necesaria para este servicio. No se registra contenido sensible en
logs. La conexión entrante se protege mediante TLS en el proxy y ACL entre
Woodpecker y el servicio; este binario sirve HTTP dentro de esa frontera privada.
El token sólo se envía al Wrapper configurado; no se siguen redirects ni proxies
del entorno. No se descarga automáticamente la clave de firmas.

## Compilar y verificar sin activar servicios

Desde la raíz:

```sh
cargo test --manifest-path services/atlas-ci-config/Cargo.toml --locked
cargo build --manifest-path services/atlas-ci-config/Cargo.toml --release --locked
# Sólo después de suministrar las variables/archivos anteriores:
services/atlas-ci-config/target/release/atlas-ci-config --check-config
```

Preflight no escucha puertos ni consulta el Wrapper. Las pruebas usan claves
públicas de fixture, mocks loopback y nombres `.invalid`; no necesitan secretos
reales. Para compilar el contenedor independiente, sin arrancarlo:

```sh
docker build -t atlas-ci-config:local services/atlas-ci-config
```

Para comprobar también el YAML con el CLI oficial, sin ejecutar el pipeline
(PowerShell, raíz del repositorio; CLI descargado previamente):

```powershell
New-Item -ItemType Directory -Force .local/ci-config-results | Out-Null
$env:ATLAS_TEST_PIPELINE_OUTPUT = Join-Path $PWD '.local/ci-config-results/managed.yaml'
cargo test --manifest-path services/atlas-ci-config/Cargo.toml --locked
if ($LASTEXITCODE -ne 0) { throw 'Pruebas fallidas' }
Remove-Item Env:ATLAS_TEST_PIPELINE_OUTPUT
docker run --rm --network=none --mount "type=bind,source=$((Get-Location).Path)/.local/ci-config-results,target=/results,readonly" woodpeckerci/woodpecker-cli:v3.18.0 --disable-update-check lint --strict /results/managed.yaml
if ($LASTEXITCODE -ne 0) { throw 'YAML incompatible' }
```

No conectar todavía este contenedor al Woodpecker productivo, ni habilitar
`WOODPECKER_CONFIG_EXTENSION_EXCLUSIVE`, `ATLAS_CI_ENABLED` o
`ATLAS_CI_CENTRAL_READY`. El modo no exclusivo tampoco proporciona aislamiento
de YAML estudiantil; la fase de pruebas se hace desconectada de producción.

## HTTP y compatibilidad

- `GET /healthz`: proceso disponible; no comprueba servicios externos.
- `POST /ciconfig`: sólo esta ruta exacta, sin query. Cuerpo máximo 1 MiB;
  plazo total de petición de 5 segundos, incluida la lectura del cuerpo (408).
- Perfil **RFC 9421 real de 3.18**, etiqueta `woodpecker-ci-extensions`:
  `("@request-target" "content-digest");created=<unix>;alg="ed25519"`.
  `Content-Digest` SHA-256 y `Signature` Ed25519 se verifican sobre bytes originales.
- No se admiten firmas legacy draft-cavage, headers múltiples/ambiguos, perfiles
  distintos, cuerpos comprimidos, trailers ni peticiones de más de 30 segundos
  (ventana futura máxima 2 segundos). Cambiar el firmante requiere nueva validación.
- 200 devuelve exclusivamente `configs: [{name, data}]`; nunca 204 ni fallback.
  401 firma; 400 formato; 403 autorización/identidad; 413 tamaño; 503 dependencia.
- Consulta al Wrapper v2 con `purpose=configuration`, sin caché. IDs de pipeline
  nulos son válidos al inicio; los IDs conocidos deben coincidir. Un 409 del
  Wrapper no se transforma en permiso ni se consulta `purpose=publication`.

El fixture `tests/fixtures/woodpecker-3.18.json` captura solicitudes HTTP loopback
emitidas por el cliente Go `httpsign v0.5.2`, con la configuración de
`server/services/utils/http.go` de Woodpecker. El cliente calcula digest y firma
automáticamente. Incluye Unicode/escapes, restricciones de método/query y una
firma Cavage válida que debe rechazarse. La semilla 42 es pública y sólo sirve
para pruebas; se verifica en el timestamp firmado. Véase la
[verificación exacta con fuentes oficiales](../../docs/atlas-ci-config-signatures.md).
Para regenerarlo con Go (herramienta de prueba, no servicio):

```sh
cd services/atlas-ci-config/tests/fixtures/generate
go run . > ../woodpecker-3.18.json
```

Usar redirección UTF-8 sin BOM (sh o PowerShell 7).

Revalidación del 2026-11-24: **15 pruebas aprobadas** (14 biblioteca/HTTP y 1 CLI),
con fixtures generados por el cliente completo y suite ejecutada sin red externa.
El perfil existente ya era compatible; no se modificó código de producción.

Las peticiones repetidas reconsultan autorización: no hay caché de permisos ni
promesa de consumo de un solo uso. No se aceptan cambios de identidad dentro de
un mismo mensaje firmado. La publicación idempotente queda a cargo del publicador.

## Plantilla y límites

La sintaxis 3.18 usa `skip_clone: true`, `labels.platform: linux/arm64` y
`pull: true`. Checkout administrado del SHA exacto, BuildKit rootless ARM64 a OCI y paso final
`publication-not-configured` con salida 78. La configuración recibida, `netrc` y
variables arbitrarias del repositorio no se incorporan. Primera aceptación para
repositorio público con Dockerfile; Compose se detecta y rechaza antes de utilizar
un Dockerfile alternativo. Varias imágenes y checkout privado requieren políticas
administradas posteriores. No hay `privileged`, socket Docker ni push al Registry.

## Validación ejecutada — 2026-11-23

- Compilación release con lockfile y dependencias offline: aprobada.
- 12 pruebas de biblioteca/HTTP y 1 prueba CLI: **13 aprobadas**, sin ignoradas.
  Incluyen el vector Go independiente, expiración, manipulación, identidad,
  límites, fallos del Wrapper, revalidación y tráfico HTTP real sólo en loopback.
- YAML generado por la suite: CLI oficial `v3.18.0 lint --strict` aprobado en
  contenedor `--network=none`. La comprobación corrigió el formato de clone,
  `pull` y selección de agente ARM64 antes de cerrar esta entrega.
- Dockerfile construido reutilizando la imagen Rust local mediante
  `--build-arg RUST_BUILDER=atlas/ci-config-test:local`; runtime Debian propio.
  Preflight aprobado con fixtures, UID/GID `65532:65532`, `--network=none`,
  `--read-only`, `--cap-drop=ALL` y `no-new-privileges`.

No se ejecutó el pipeline generado ni un build ARM64 real. No se contactó al
Wrapper, Woodpecker o NAS productivos; no se habilitaron CI ni modo exclusivo.
El publicador protegido, el canal OCI y el aislamiento real siguen pendientes.
