# Telemetría de K3s en Atlas

El panel **Clúster** usa la sesión de administrador del Wrapper. Lee el estado `Ready`, el rol y la arquitectura del inventario de Kubernetes. Lee CPU y memoria de Metrics Server y las presenta como porcentaje de la capacidad del nodo. Si una muestra está ausente o tiene más de dos minutos, muestra «Sin datos» para ese recurso. Metrics Server no publica uso de disco en esa API.

Antes de aplicar `rbac.yaml`, verifica que el Deployment `atlas-wrapper/backend` usa la cuenta `atlas-cd-observer` y que mantiene el token proyectado. El rol concede listar nodos y muestras de nodos. El backend usa TLS y la identidad proyectada por K3s. La respuesta a la interfaz contiene nombres, roles, arquitectura, estado y porcentajes.

```bash
k3s kubectl apply --server-side --dry-run=server -f rbac.yaml
k3s kubectl apply --server-side -f rbac.yaml
k3s kubectl auth can-i list nodes --as=system:serviceaccount:atlas-wrapper:atlas-cd-observer
k3s kubectl auth can-i list nodes.metrics.k8s.io --as=system:serviceaccount:atlas-wrapper:atlas-cd-observer
k3s kubectl top nodes
```
