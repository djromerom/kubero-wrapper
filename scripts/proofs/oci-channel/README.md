# Prueba offline del canal OCI

El resultado y los requisitos están en
[ci-oci-channel-feasibility.md](../../../docs/ci-oci-channel-feasibility.md).

Desde la raíz, PowerShell:

```powershell
./scripts/proofs/oci-channel/run-proof.ps1
```

Usa una imagen Python ya disponible (`atlas/ci-config-test:local` por defecto),
mocks en proceso, filesystem temporal y Docker sin red. Prueba 17 casos y una
exportación OCI real mínima con BuildKit local. No arranca servicios de Atlas ni
publica imágenes. `-PythonImage` permite otra imagen local con Python 3.11+ y root.

El arnés no es código de producción: no valida JWT real, no consulta APIs reales,
no garantiza aislamiento Kubernetes ni implementa el publicador Rust. El recibo
`collected-not-published` no debe tratarse como publicación ni éxito de CI.
