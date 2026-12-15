# Estado de Atlas CD

Actualizado el 14 de diciembre de 2026, hora de Bogotá.

## Recorrido real en Atlas · 14 de diciembre de 2026, Bogotá

- El registro de **Cronometro Piloto CD** se hizo desde el Wrapper con el fork público y la rama dedicada. El constructor de Woodpecker procesó las dos revisiones. CD quedó habilitado solo para este proyecto, en el namespace `atlas-proyectos-production`. [Proyecto piloto](https://atlas.atlasfy.site/projects/f1f367c7-f7f5-4da4-9c31-ec5ded8529dd) · [Rama de prueba](https://github.com/atlas-uninorte-pruebas/atlas-prueba-cronometro/tree/atlas-cd-prueba-20261214)
- El alta inicial produjo la ejecución #3 desde `2486d8bd3733`. El worker Maia ejecutó el digest ARM64 `sha256:adfb091f0d0d9d7a2d2cacfba40786fae3b86d7f4cabf5d89c7f81cfc1e38153`.
- El push `e0582283ea22` entró por el webhook y disparó la ejecución #4. Kubero conservó el UID de la aplicación y Hyas ejecutó el nuevo digest ARM64 `sha256:410ff16f42f4be3b6a6a0b4b172b1e560e6bd7c08f1478312c1dce9ef2c5f715`. Desde internet se comprobó HTTPS válido y el título «Cronómetro · Revisión 2» en la misma URL. [Aplicación pública](https://atlas-f1f367c7f7f54da49c31ec5ded8529dd.atlasfy.site/)
- Desde el Wrapper la conexión HTTPS se reinició en ambas revisiones. Atlas mostró «Listo» tras observar el rollout y el digest de la segunda revisión. La confirmación «Desplegado» y el registro de la URL visible en Atlas siguen pendientes de que el verificador del clúster pueda completar la sonda.
- La interfaz reparada en `29bb232` quedó sirviendo en Atlas. El backend activo conservó el constructor del [PR #48](https://github.com/djromerom/kubero-wrapper/pull/48) y se verificó la migración 018.

## Integración de altas y pushes · 14 de diciembre de 2026, Bogotá

- La versión candidata conecta una publicación ARM64 de CI al despliegue en Kubero y recibe pushes firmados de GitHub para la rama registrada. La prueba local de CD aplica una segunda imagen a la misma aplicación Kubero y conserva la URL.
- «Listo» significa que el verificador ya observó el digest correcto, el rollout y la ruta al servicio dentro de K3s. Mientras quede pendiente la sonda pública, Atlas vuelve a verificar. «Desplegado» requiere una respuesta pública válida con la cadena y el nombre TLS verificados.
- Sharik reportó una publicación desde un registro nuevo con la extensión y el publicador centrales. El inventario del backend activo registró publicaciones ARM64 de CI y el CD general apagado. La versión candidata aún requiere activar el webhook de la GitHub App y preparar el destino de pruebas separado de Cronómetro. [Configuración y prueba de aceptación](../deploy/k3s/atlas-wrapper/cd-projects/README.md)

## Registro y publicación · antecedentes

- Se comprobó el registro de un repositorio GitHub desde Atlas. Woodpecker informó ejecuciones manual y de push exitosas para el repositorio de prueba, configurado para construir y publicar en Linux/ARM64. Queda por verificar esa cadena completa a partir de un registro nuevo, correlacionando la ejecución de Atlas, el pipeline y el digest del NAS.
- `main` incorpora la activación automática del repositorio en Woodpecker y el vínculo a la extensión central. La extensión local genera un workflow administrado para repositorios públicos compatibles con Dockerfile. El publicador protegido sigue pendiente. La plantilla mantiene un fallo explícito al final para que una compilación OCI por sí sola no se declare publicada.

## Paso 4 · Kubero y K3s

- El Wrapper aislado verificó en el NAS un índice OCI y su manifiesto Linux/ARM64. Solicitó un pipeline y una KuberoApp nuevos en Kubero. El worker Hyas registró `Pulling` y `Pulled` y dejó lista una réplica con el mismo digest. El ensayo usó una imagen ya publicada y una aplicación sin Ingress.
- El backend conserva las migraciones de intentos y destinos, el vínculo CI → CD y la verificación de procedencia, digest, generación y recursos observados. Las pruebas con servicios simulados cubren intentos idempotentes, imagen incorrecta, CI fallido y preservación de identidad. Los indicadores de habilitación conservan sus valores predeterminados desactivados.

## Paso 5 · Sonda pública en el Wrapper aislado · 14 de diciembre de 2026, Bogotá

**Pendiente de infraestructura.** Se dejó en pausa la gestión del permiso de salida.

- El cronómetro dio HTTP 200 con TLS válido desde una red externa. Las rutas internas por el Service y Traefik también devolvieron HTTP 200. Desde el nodo y el pod aislado, la conexión al nombre público se reinició antes de recibir un certificado. El observador devolvió `Pending`. La evidencia identifica el tramo de salida al destino público antes de HTTP, con el equipo responsable todavía por determinar.
- El piloto original confirmaba «Disponible» tras observar el rollout, el digest y los endpoints y obtener un 2xx público con TLS válido. El despliegue en K3s se completa antes de esa sonda. «Desplegado en K3s · acceso público sin confirmar» describe el resultado cuando el rollout pasó y la verificación HTTPS sigue pendiente.
- Para retomar, hace falta una salida autorizada a `piloto-cd.atlasfy.site:443` desde el verificador aislado. Si infraestructura proporciona un proxy CONNECT aprobado, `ATLAS_CD_HTTPS_PROXY` se configura solo en el proceso aislado y conserva la validación TLS al destino. [Criterios de verificación](cd-first-verification.md) · [Kit del piloto](../deploy/cd-pilot/README.md)

## Prueba final del flujo

Registrar un repositorio compatible sin configuración CI propia, rastrear el commit y el digest ARM64 desde Woodpecker y el NAS hasta K3s, comprobar la URL desde internet y probar un segundo push visible en la misma URL. Un repositorio incompatible debe mostrar «Requiere atención» con el motivo del fallo. La confirmación automática de «Desplegado» depende de la sonda del paso 5.
