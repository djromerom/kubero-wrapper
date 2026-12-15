# Actualización automática de Atlas

El nodo `k3s-atlas` consulta `nuevo-wrapper` en `djromerom/kubero-wrapper` cinco minutos después de cada ejecución. Si cambia `backend/` o `frontend/`, espera a que los tres flujos de GitHub Actions pasen para el mismo SHA. Compila en ARM64 solo los componentes modificados, publica sus imágenes en el NAS y las instala por digest. El backend se actualiza primero y se comprueba su respuesta a través del frontend. El frontend se comprueba contra el HTML y el JavaScript de su imagen. Si falla el despliegue, el actualizador restaura los digests que cambió y espera otro commit. El backend usa la estrategia `Recreate`, por lo que su actualización puede interrumpir brevemente la API.

El job usa los permisos de Docker, K3s y el Registry que ya tiene el host. Limita la escritura en `nuevo-wrapper` a los colaboradores autorizados para desplegar. El job no requiere credenciales de GitHub en el nodo.

## Cambios de esquema y configuración

El backend aplica migraciones SQLx cuando arranca. El actualizador compara las migraciones de la revisión con el registro de PostgreSQL y detiene el despliegue si detecta una migración nueva, pendiente o alterada. Antes de entregar un esquema nuevo, coordina un respaldo y una prueba de restauración. El backend anterior puede rechazar un esquema con migraciones desconocidas, incluso si solo agregan columnas. Nunca edites una migración ya aplicada.

Los manifiestos de producción incluyen plantillas que deben renderizarse con los valores y ajustes reales de Atlas. Si cambian, revisa las diferencias con producción y valida `kubectl apply --dry-run=server` en el contexto correcto. Tras aplicar los manifiestos revisados, registra el SHA exacto con `python3 /usr/local/libexec/atlas-wrapper-release.py --confirm-config <sha>`. Las imágenes seguirán pasando por las mismas comprobaciones del actualizador. La identidad de telemetría, descrita por separado, se habilita de forma explícita.

## Activar y comprobar

Copia esta carpeta a `k3s-atlas` y ejecuta `bash install.sh` como administrador. El instalador verifica conectividad, imágenes, esquema y respuesta de los despliegues actuales, y reemplaza el temporizador anterior del frontend. El temporizador queda habilitado tras reinicios.

```bash
systemctl list-timers --all atlas-wrapper-release.timer
journalctl -u atlas-wrapper-release.service -n 80 --no-pager
```

Para suspender nuevas actualizaciones, ejecuta `systemctl disable --now atlas-wrapper-release.timer`. El registro `/var/lib/atlas-wrapper-release/pending.json` permite recuperar una entrega interrumpida. Si el manifiesto activo cambió durante esa entrega, compara los UID y digests del registro con el clúster antes de reanudar. Para reintentar una revisión restaurada tras diagnosticar el fallo, pausa el temporizador, elimina `failed-revision` en el mismo directorio y reactívalo.
