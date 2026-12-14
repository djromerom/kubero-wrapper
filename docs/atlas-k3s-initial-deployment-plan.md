# Primer despliegue de Atlas Wrapper en K3s ARM64

Estado: preparación local, 2026-11-25. El operador confirma K3s ARM64, namespace atlas-wrapper existente, StorageClass local-path, Traefik en kube-system con app.kubernetes.io/name=traefik, Cloudflare Tunnel mediante systemd en k3s-atlas y Registry privado en NAS. No se ha consultado ni modificado el clúster durante esta tarea. Woodpecker, Kubero y el canario quedan fuera del alcance; no hay commits ni despliegues.

## Implementado en el repositorio

Los manifiestos están en [deploy/k3s/atlas-wrapper/](../deploy/k3s/atlas-wrapper/README.md). Son propuestas pendientes de completar y validar, no recursos instalados.

| Componente | Preparado | Pendiente |
| --- | --- | --- |
| Backend | Dockerfile existente; Deployment de una réplica con Recreate; Service backend:3000; secretos referenciados; readiness real y liveness separada | Imagen de producción ARM64, digest NAS y validación en K3s |
| Frontend | Dockerfile reutilizado con etapa Node 24; SPA y proxy /api/; Service, Deployment sin root y escritura solo en /tmp | Imagen ARM64, digest NAS y dominio |
| PostgreSQL | StatefulSet PostgreSQL 16 Alpine, PVC 10 GiB retenido en local-path, Service interno, rol atlas no superusuario y base kubero_wrapper | Capacidad/binding, secretos, backup/restauración. No se presupone Pigsty |
| Redis | Deployment Redis 7 Alpine, Service privado, ACL externa y probe autenticada | ACL/contraseña coherentes con URL del backend; sin PVC porque solo sirve Pub/Sub |
| Acceso | Ingress para Traefik existente; NetworkPolicies limitadas a atlas-wrapper con peer kube-system + app.kubernetes.io/name=traefik | Host, verificación CNI/hostNetwork y ruta del Tunnel existente |
| Identidad | ServiceAccount propio sin RBAC ni token, referencia a credencial NAS de lectura | Importar secretos externos y verificar confianza TLS hacia NAS en los nodos |

Se excluyeron .env y variantes de los contextos Docker. No se cambia el sitio frontend/nginx.conf: el ConfigMap principal permite ejecutarlo como usuario 101 con raíz de solo lectura. PostgreSQL/Redis conservan las familias Alpine de Compose; no copiar credenciales ni puertos publicados del entorno de desarrollo.

## Topología y límites

Navegador HTTPS → Tunnel systemd en k3s-atlas → Traefik en kube-system → Ingress → frontend/Nginx → backend:3000 → PostgreSQL/Redis.

Namespace independiente **atlas-wrapper**. Todos los Services son internos, incluido el headless de PostgreSQL. No hay manifiesto cloudflared, nueva instalación Traefik ni acceso público directo a PostgreSQL/Redis/backend. El Ingress propone origen HTTP privado en entrypoint web: comprobar Host, redirecciones y aceptación de ese tramo. Si se requiere TLS al origen, completar certificado/SNI/CA y adaptar Ingress sin desactivar verificaciones.

NetworkPolicy deniega entrada por defecto y permite únicamente Traefik→frontend→backend→PostgreSQL/Redis. La salida permanece abierta para DNS/HTTPS; no se presenta como aislamiento total de egress. Confirmar implementación CNI y origen Traefik identificable por selectores, especialmente con hostNetwork/SNAT.

Redis publica eventos pero no distribuye suscripciones entre réplicas en el backend actual: **una réplica, sin HPA ni promesa de alta disponibilidad**. Recreate evita solapamiento normal durante actualizaciones y acepta una breve interrupción.

## Configuración y secretos obligatorios

El ConfigMap fija **ATLAS_CI_ENABLED=false**, **ATLAS_CI_CENTRAL_READY=false**, ATLAS_CI_MODE=central y ATLAS_CI_ALLOW_HTTP_LOOPBACK=false. No montar credenciales de Woodpecker, NAS de publicación ni Configuration Extension.

- Configuración pública: HOST, PORT, FRONTEND_URL HTTPS, JWT_EXPIRY_HOURS, GITHUB_API_URL y callback HTTPS.
- atlas-backend: DATABASE_URL, REDIS_URL y JWT_SECRET estable y aleatorio.
- atlas-postgres: contraseñas distintas de administrador e identidad de aplicación; el backend solo recibe la URL del rol atlas.
- atlas-redis: contraseña y ACL; usuario anónimo desactivado, permisos de conexión/PING/publicación sin administración.
- atlas-registry-pull: dockerconfigjson NAS de solo lectura para descargar imágenes.
- atlas-github opcional: GITHUB_CLIENT_SECRET. Completar GITHUB_APP_ID, GITHUB_APP_SLUG, GITHUB_CLIENT_ID y callback para vincular repositorios y registrar proyectos reales.

El login/registro por correo y contraseña funciona sin GitHub. Google sigue sin funcionamiento. DATABASE_URL, REDIS_URL, JWT_SECRET y GITHUB_CLIENT_SECRET requieren variables mediante secretKeyRef; no implementan _FILE. Omitir variables CI _FILE a archivos inexistentes, que se procesan incluso con CI apagado.

El [README de manifiestos](../deploy/k3s/atlas-wrapper/README.md) especifica nombres, claves, ACL, coherencia de contraseñas, importación sin valores versionados y comandos de dry-run que no imprimen secretos.

## Readiness y migraciones

backend/src/health.rs proporciona:

- /api/ready y /api/health: SELECT 1 incluyendo adquisición de conexión, con límite total de 2 segundos; HTTP 200 con db=true o HTTP 503 con db=false. No devuelve errores de conexión ni credenciales.
- /api/live: HTTP 200 independiente de PostgreSQL y Redis.
- Readiness Kubernetes con timeout de 3 segundos; startupProbe a liveness permite hasta 10 minutos. La liveness no reinicia el proceso por una caída externa de PostgreSQL.

SQLx aplica automáticamente las 14 migraciones antes de escuchar. No existe --migrate-only ni Job separado; no utilizar --check-ci-config para validar DB/migraciones. PostgreSQL inicializa rol/base solo con PGDATA vacío. El rol atlas posee la base para DDL y la extensión confiable uuid-ossp, sin ser superusuario.

Una base existente requiere respaldo y revisión previa: hay migraciones que transforman datos históricos. Comprobar _sqlx_migrations, no alterar versiones anteriores. No regenerar JWT_SECRET al reiniciar. Rotar un Secret PostgreSQL no cambia automáticamente contraseñas en una base persistida.

## Validaciones y criterios de avance

1. Completar copia privada de YAML en .local/atlas-wrapper/rendered/: dominio y referencias **por digest** de las cuatro imágenes; preparar secretos externos. Namespace, local-path y selectores Traefik ya están resueltos. Los placeholders restantes impiden aplicar destinos inventados.
2. Ejecutar pruebas y validador local. Verificar ARM64 con Dockerfiles de producción antes de publicar imágenes en una fase autorizada. Las pruebas locales AMD64 no demuestran ejecución ARM64.
3. Ejecutar los kubectl apply --dry-run=server individuales del README cuando proceda la validación. **El namespace ya existe**; verificar el contexto y conservar sus etiquetas, sin recrearlo. No aplicar el directorio completo. La validación del servidor y la conectividad real siguen pendientes.
4. En una fase autorizada: identidad/configuración/secretos y NetworkPolicy; PostgreSQL/Redis; backend y migraciones; frontend; Ingress y ruta del Tunnel. Detenerse ante errores de PVC, secretos, migración o probes.
5. Comprobar HTTPS, cuenta/login, callback GitHub si procede y ambos indicadores CI apagados. El registro de proyectos queda bloqueado por CI pendiente; no construye ni despliega aplicaciones estudiantiles.
6. Verificar persistencia con cuenta de prueba y mismo UID de PVC tras reiniciar PostgreSQL/backend. Respaldar y restaurar en base aislada antes de guardar datos reales. No borrar PVC como prueba de persistencia.

Pruebas añadidas: unidad/HTTP de probes, validación estática de 20 recursos y casos negativos de alcance/CI/réplicas/secretos/red; prueba local reproducible en Docker Desktop de PostgreSQL, Redis, backend y Nginx. Véanse comandos y alcance en el [README](../deploy/k3s/atlas-wrapper/README.md#prueba-local-reproducible).

Resultados locales:

- Once pruebas de manifiestos pasan; los 20 recursos se analizan y se rechazan CI activo, secretos inline, otros namespaces, backend duplicado y entradas de red excesivas. Incluyen 22 casos de tráfico (4 permitidos y 18 rechazados), selectores Traefik combinados con AND, local-path y ausencia de aislamiento egress en las políticas propuestas. No simulan CNI/NAT ni otras políticas instaladas.
- Cargo test y compilación Rust terminan correctamente en el contenedor de pruebas, incluyendo los tres tests nuevos de probes. Las pruebas marcadas ignored no se ejecutan con ese comando.
- La prueba local completa pasa en AMD64: 14 migraciones con rol no superusuario, Redis rechaza acceso anónimo y acepta ACL, readiness 200→503→200 y liveness 200 con DB detenida, cuenta y esquema conservados al recrear PostgreSQL con el mismo volumen, JWT válido tras recrear backend, Nginx sin root/read-only sirviendo SPA y API, y cero ejecuciones CI. Se usa un cliente HTTP dentro de la red Docker interna, sin publicar puertos; el runtime backend tiene las mismas dependencias Debian que el Dockerfile de producción, con binario de pruebas sin optimización release.
- El Dockerfile del frontend compila con Node 24 mediante npm ci y npm run build. npm ci reporta tres alertas de dependencias (una moderada y dos altas), pendientes de evaluar antes de exposición pública; no se alteró el lockfile ni se aplicaron actualizaciones forzadas.
- Pendientes de infraestructura: ejecución ARM64 de imágenes finales, admisión/CNI/fsGroup, dry-run del servidor, ruta Traefik/Tunnel y prueba de restauración. No se presenta la validación local como despliegue probado en K3s.

## Rollback posterior

Retirar únicamente la ruta pública nueva y volver a imágenes compatibles con el esquema. Retener PVC y secretos. Cambiar imagen no revierte migraciones: restaurar un backup previamente probado cuando corresponda. Retain protege frente a eliminación/escalado del StatefulSet, no frente al borrado explícito de PVC o namespace. No tocar otros Tunnels, Traefik global ni entornos Woodpecker/Kubero/canario.

Fuentes: [probes Kubernetes](https://kubernetes.io/docs/concepts/workloads/pods/probes/), [StatefulSets y PVC](https://kubernetes.io/docs/concepts/workloads/controllers/statefulset/), [imagen PostgreSQL](https://hub.docker.com/_/postgres), [versiones de Node.js](https://nodejs.org/en/about/previous-releases).
