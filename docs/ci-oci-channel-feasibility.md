# Canal OCI protegido: prueba de viabilidad

Fecha: 2026-11-24. Alcance: Woodpecker **v3.18.0**, contrato Atlas v2,
recolección previa al futuro `atlas-ci-publisher`. No se implementa el publicador.

## Decisión

Reutilizar **el PVC temporal del workflow, pasos secuenciales administrados y un
recolector separado del builder**. El recolector entrega el OCI por HTTPS a un
receptor protegido que lo copia a su propio directorio temporal privado. Ese
receptor será una función del futuro servicio Rust, no un nuevo servicio de
almacenamiento. No hacen falta S3, MinIO ni un Registry de staging.

Viabilidad **condicionada a las garantías de infraestructura indicadas abajo**.
El formato OCI y la correlación de identidades tienen mecanismos disponibles;
el aislamiento real de K3s, los tokens de sus pods y BuildKit rootless todavía
no se han probado. La simulación no demuestra esas propiedades del clúster.

| Alternativa | Ventaja | Coste / límite | Decisión |
|---|---|---|---|
| PVC del workflow → paso recolector → directorio privado del receptor | Reutiliza la salida y almacenamiento existentes; el builder termina antes de montar la identidad del recolector | Exige exclusividad del pipeline, ausencia de otros escritores y transferencia antes del cleanup | **Elegida** |
| Cliente BuildKit protegido recibe OCI directamente, sin pasar por workspace | Evita manipulación del archivo compartido | Reorganiza quién ejecuta checkout/buildctl, sesiones y acceso al daemon; mayor cambio que la plantilla actual | Reserva si no puede garantizarse la exclusividad del PVC |
| Registry de staging o almacenamiento de objetos | Facilita transporte/reintentos distribuidos | Añade credenciales, ACL, retención y un componente que por sí solo tampoco demuestra procedencia | Innecesario para el primer piloto |
| Montar secretos NAS en un paso de build/push | Poco código | Rompe la separación de credenciales requerida | Descartada |

Un volumen y un SHA-256, solos, no autentican procedencia. La garantía viene de
controlar quién ejecuta los pasos y puede escribir el volumen, y de identificar
la ejecución mediante los planos de control, no mediante JSON del estudiante.

## Evidencia en Woodpecker 3.18 y BuildKit

Fuentes oficiales consultadas, fijadas por versión:

- [Compiler: convert.go](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/pipeline/frontend/yaml/compiler/convert.go):
  cada paso recibe un UUID ULID y monta el volumen del workflow. Los plugins
  usan base `/woodpecker`; los pasos de comandos conservan la base configurada.
- [Modelo Step](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/model/step.go)
  y [modelo Workflow](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/model/workflow.go):
  exponen UUID del paso, pipeline_id, estado, exit_code y workflow.id.
- [GET pipeline/config](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/api/pipeline.go):
  el detalle carga workflows y sus hijos; `/api/repos/{repo_id}/pipelines/{number}/config`
  permite contrastar la configuración guardada. No basta comparar nombres de pasos.
- [Queue](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/pipeline/queue.go)
  y [agent runner](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/agent/runner.go):
  workflow.id se pasa como taskUUID al runtime. Pese al nombre, no hay que exigir
  formato UUID al valor `woodpecker-ci.org/task-uuid`.
- [Backend Kubernetes: pod.go](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/pipeline/backend/kubernetes/pod.go):
  nombre `wp-<step.UUID>` normalizado a DNS; etiqueta task-uuid puesta por el
  agente. `backend_options.kubernetes.serviceAccountName` sólo se aplica con
  `backend-k8s-service-account-name-allow-from-step` habilitado por el operador.
  **No interpretar `:ro` como protección:** `pvcVolume` fija ReadOnly=false y
  `volumeMount` no activa ReadOnly. Requerirlo necesita enforcement adicional.
- [Runtime del paso](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/pipeline/runtime/step.go)
  y [backend Kubernetes](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/pipeline/backend/kubernetes/kubernetes.go):
  se espera el paso y se destruye su pod; al destruir el workflow se elimina su
  PVC. Un recolector tardío después del pipeline no es una estrategia fiable.
- [BuildKit: OCI exporter](https://github.com/moby/buildkit/blob/v0.20.2/README.md#oci-tarball):
  `buildctl build ... --output type=oci,dest=...` exporta el archivo en el cliente;
  también permite stdout. No necesita push ni credenciales NAS.
- [Kubernetes: TokenReview y tokens vinculados a pods](https://kubernetes.io/docs/reference/access-authn-authz/service-accounts-admin/#verifying-and-inspecting-private-claims):
  permiten autenticar ServiceAccount y obtener nombre/UID del pod. Decodificar un
  JWT sin validar firma, audiencia y vigencia no sustituye esa comprobación.

## Cadena de confianza seleccionada

1. La extensión conserva firma HTTP comprobada, autorización v2 y YAML central
   exclusivo. El servidor, agente, imágenes administradas, API Kubernetes y
   backend se consideran confiables; estudiante, Dockerfile y OCI no.
2. Checkout administrado del SHA autorizado a un contexto limpio. El código del
   estudiante sólo se ejecuta dentro de los sandboxes BuildKit, nunca como script
   del host/pod administrado. Fijar frontend e imágenes y limitar entitlements,
   contextos, variables y cachés; no admitir `security.insecure`, host network o
   opciones que permitan al RUN alcanzar el cliente/daemon/host.
3. BuildKit exporta `/atlas/output/image.tar`, fuera de `/atlas/source`, sin push.
   El directorio de salida debe crearlo el código administrado; no aceptar una
   ruta, enlace o metadata de procedencia elegida por el proyecto.
4. Tras finalizar y retirar el builder, arranca `collect-oci` con binario e imagen
   fijados, sin ejecutar/importar archivos del repositorio ni comandos variables.
   Conservando un paso de comandos, lee `/atlas/output/image.tar`. Si se usa un
   plugin, ajustar a `/woodpecker/output/image.tar` por el remapeo del mismo PVC.
   No mezclar las dos rutas sin probar el YAML compilado.
5. Sólo el recolector recibe su token de ServiceAccount ligado al pod. No tiene
   permisos Kubernetes de crear/modificar pods, Secrets, PVCs o tokens. El builder
   y checkout usan cuentas con automount deshabilitado. No se guarda el token en
   el workspace ni se pasa a `--secret` de BuildKit.
6. El recolector transmite bytes al receptor por HTTPS. Run/repo/número enviados
   son únicamente pistas de búsqueda. El receptor usa **TokenReview** contra un
   apiserver fijado y obtiene identidad y UID; después consulta el pod vivo y
   exige namespace, SA, UID, imagen y comando administrados.
7. Consulta Wrapper con su propio token `purpose=publication`: verifica contrato,
   IDs positivos, run/SHA/orígenes/destino/plataforma/vencimiento. Consulta repo,
   pipeline y configuración por API Woodpecker con credencial propia de lectura.
   El pod debe corresponder a `wp-<uuid>` del paso recolector **actual**, y su
   task-uuid al workflow.id devuelto. No confiar sólo en etiquetas: comprobar
   también UID, especificación, RBAC y control de quién puede crear ese pod.
8. Exigir checkout/build exitosos, pipeline activo, plantilla administrada exacta,
   ningún workflow/servicio paralelo y ningún otro usuario del PVC. Para el primer
   piloto, rechazar `rerun_count != 0`: un retry de Atlas crea un run nuevo. Esto
   evita atribuir resultados de un reinicio manual de Woodpecker al mismo run.
9. Copiar una vez al almacenamiento **privado del receptor**, validando tar y
   digests sin ejecutar capas. Registrar identidad, UUID/UID, versión de política,
   hash del archivo y digest del manifiesto raíz. Revalidar identidad/autorización
   al terminar. El recibo vale por la custodia del receptor; no es una atestación
   criptográfica portable ni certifica que la aplicación sea segura/reproducible.
10. `collected-not-published` sólo confirma custodia. El futuro publicador volverá
    a consultar `purpose=publication`, publicará y verificará NAS. El paso final
    del pipeline seguirá esperando confirmación de publicación. **La plantilla
    actual mantiene `publication-not-configured` y salida 78 sin cambios.**

El vínculo SHA→OCI descansa en el checkout/build administrados y aislados. Las
etiquetas de imagen y metadatos BuildKit enviados por un cliente no autenticado
no prueban ese vínculo. Si se permite escribir en el PVC durante la recolección,
ejecutar código estudiantil fuera de BuildKit o sustituir la plantilla, esta
arquitectura **no garantiza procedencia** y debe bloquearse.

## Prueba mínima reproducible

Archivos: [scripts/proofs/oci-channel](../scripts/proofs/oci-channel).
Python estándar se usa exclusivamente como arnés de viabilidad, sin dependencias
nuevas; el servicio futuro sigue previsto en Rust. No hay listener, Registry,
cliente de publicación ni cambios al backend o extensión.

Desde PowerShell en la raíz:

```powershell
./scripts/proofs/oci-channel/run-proof.ps1
```

Requiere Docker Desktop Linux con exportación OCI y la imagen local ya disponible
`atlas/ci-config-test:local` (contiene Python 3). Puede suministrarse otra imagen
**preinstalada** con Python 3.11+ y usuario root mediante `-PythonImage`.
El script no descarga imágenes ni paquetes. Root y SETUID/SETGID sólo se usan en
el contenedor desechable para comprobar denegación a otro UID; no son permisos
propuestos para el recolector de producción.

El comando ejecuta la suite con `--network=none`, filesystem del contenedor de
sólo lectura, código montado de sólo lectura y tmpfs desechable. Después exporta
`FROM scratch + COPY index.html`, plataforma `linux/arm64`, sin RUN, sin red ni
push; valida el OCI real en otro contenedor aislado. Artefacto local en
`.local/oci-channel-export/image.tar`, ignorado por Git.

Para ejecutar sólo la simulación en un host con Python:

```sh
python -B -m unittest discover -s scripts/proofs/oci-channel -v
```

La prueba de UID requiere Linux/root con permisos SETUID/SETGID. El sandbox de
Windows denegó crear hardlinks; usar el comando Docker para la suite completa.

## Resultados observados

- **17 pruebas aprobadas en Linux, cero fallidas y cero ignoradas.**
- Correlación pod/step/workflow/pipeline/Wrapper; propósito publication;
  rechazo de token desconocido/revocado, audiencia/SA incorrecta, UID sustituido,
  etiquetas copiadas, otro run, SHA/autor/IDs/destino distintos, expiración y rerun.
- Rechazo de build incompleto, escritor concurrente, configuración no administrada,
  revocación durante lectura, AMD64, blob corrupto, traversal, enlaces, duplicados
  y exceso de tamaño. No se extrae el tar.
- Reintento idéntico conserva el recibo; otro contenido no sobrescribe la copia.
  Cambiar el workspace después no cambia el artefacto privado.
- Prueba real de permisos: UID 65534 puede escribir el workspace de prueba, pero
  no puede leer ni escribir artefacto/recibo del directorio privado 0700.
- Exportación OCI real y validación aprobadas con Docker Buildx **v0.38.0**,
  BuildKit local **v0.34.0**, driver Docker. Manifiesto observado:
  `sha256:01e8f73f882ce979d2bb63fdc764ff11b01f0ae4a8aa6419fc0f7c4328a929a1`.
  El digest puede cambiar al regenerar el contexto; no es un pin de producción.

Lo simulado: TokenReview, GET/LIST Kubernetes, API Woodpecker, autorización v2,
política compilada y ausencia de escritores. Son dobles en proceso, no llamadas
HTTP ni validación JWT real. La vigencia se adapta a segundos Unix en el fixture;
el contrato real conserva RFC3339. La política de prueba es un marcador fijo,
no un validador completo de YAML. El parser admite un subconjunto pequeño de OCI,
no todos los índices/atestaciones que BuildKit puede emitir.

Lo **no demostrado**: un pipeline Woodpecker real, checkout de GitHub real,
ejecución de instrucciones RUN en ARM64, BuildKit rootless en K3s, confinamiento
de procesos/red/cachés, permisos reales de PVC/token, publicación NAS o recuperación
transaccional tras caída. El scratch ARM64 prueba exportación/configuración de
plataforma, no ejecución ARM64. No hay firma del recibo, base de datos ni garantía
durable de idempotencia de publicación; ésas siguen siendo tareas del publicador.

## Requisitos concretos para infraestructura

| Requisito | Evidencia necesaria antes del piloto |
|---|---|
| Backend Kubernetes Woodpecker 3.18 | Confirmar backend/versión; esta elección no presume que el agente central ya esté configurado así |
| Namespace/agente central restringido | Sólo el agente autorizado crea pods/monta PVCs; estudiantes no pueden cambiar extensiones, SA, volúmenes, imágenes, comandos o política del repositorio |
| Política exclusiva | Validar offline primero; sólo activar con autorización posterior. Ningún YAML estudiantil, servicio paralelo, paso adicional o variable que altere comandos |
| PVC temporal existente | Tamaño/cuota, montaje secuencial en nodos, RWO/RWX y limpieza; acceso exclusivo hasta copiar al receptor; no depender de `:ro` |
| Identidad del recolector | Cuenta específica, token proyectado ligado al pod, audience exacta del clúster, automount sólo en recolector; no usar tokens legacy sin pod |
| Permisos del receptor | TokenReview y lectura mínima de pods/inventario de montajes; lectura Woodpecker; token Atlas de publication fuera del pipeline |
| Audiencia | El camino mínimo reutiliza el token proyectado del apiserver sin RBAC para el recolector. La audience del fixture es ilustrativa. Una audience personalizada necesita proyección explícita; no la proporciona el YAML mostrado por Woodpecker |
| BuildKit | Versión/digest ARM64 real, sandbox de procesos, sin privilegios/sockets host/entitlements inseguros; no asumir que rootless basta ni habilitar no-process-sandbox para pasar pruebas |
| Red | Sólo recolector→receptor HTTPS; receptor→apiserver/Wrapper/Woodpecker. Builder sin NAS ni endpoint de publicación ni credenciales del recolector |
| Directorio privado | Volumen del receptor no montado en ningún pod del workflow, permisos/ACL, cuota/retención; almacenamiento existente suficiente, sin servicio nuevo |
| Tiempo y límites | Relojes sincronizados; límites de tamaño/transferencia y espera que quepan en expires_at; fallar cerrado si auth/estado cambian |

Si alguna garantía no es aplicable al backend real, no pasar a publicar: evaluar
la recepción directa desde un cliente BuildKit protegido antes de añadir más
almacenamiento. No se modificaron K3s, Helm, Registry, flags CI/exclusivo ni
secretos. Sin commits ni despliegues reales.
