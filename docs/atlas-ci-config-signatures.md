# Compatibilidad de firmas: Woodpecker v3.18.0

Verificación del 2026-11-24. **El verificador existente es compatible con el
perfil HTTP Signatures RFC 9421 emitido por esta versión**, usando el endpoint
`POST /ciconfig` sin query. No se encontró una incompatibilidad que requiriera
modificar el verificador o el backend. El contrato v2 permanece intacto.

## Evidencia en código oficial

- [Woodpecker v3.18.0 go.mod, línea 56](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/go.mod#L56)
  fija `github.com/yaronf/httpsign v0.5.2`.
- [Cliente de extensiones, líneas 45–83](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/services/utils/http.go#L45)
  selecciona Ed25519, `NewSignConfig()`, componentes `@request-target` y
  `content-digest`, y etiqueta `woodpecker-ci-extensions`. Aunque su variable se
  llama `pubKeyID`, se pasa a `SetSignatureName`: es la etiqueta, no un parámetro
  `keyid` de la firma.
- [Serialización y envío](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/services/utils/http.go#L108)
  usan `json.NewEncoder(...).Encode(...)`, `http.NewRequestWithContext` y
  `Content-Type: application/json`. El cuerpo incluye el LF final del encoder.
- [Configuration Extension](https://github.com/woodpecker-ci/woodpecker/blob/v3.18.0/server/services/config/http.go)
  utiliza ese cliente para enviar repo, pipeline, netrc y configuración.
- [httpsign v0.5.2](https://github.com/yaronf/httpsign/blob/v0.5.2/README.md)
  implementa RFC 9421. Su [cliente](https://github.com/yaronf/httpsign/blob/v0.5.2/client.go#L103)
  genera automáticamente Content-Digest antes de firmar; su
  [configuración por defecto](https://github.com/yaronf/httpsign/blob/v0.5.2/config.go#L32)
  incluye `created` y `alg`. El nombre de la biblioteca no implica draft-cavage.

## Formato comprobado

```text
Content-Digest: sha-256=:<base64 SHA-256 de los bytes originales>:
Signature-Input: woodpecker-ci-extensions=("@request-target" "content-digest");created=<unix>;alg="ed25519"
Signature: woodpecker-ci-extensions=:<base64 firma Ed25519>:
```

La base firmada para este endpoint tiene tres líneas, separadas por LF y sin LF final:

```text
"@request-target": /ciconfig
"content-digest": sha-256=:<base64 digest>:
"@signature-params": ("@request-target" "content-digest");created=<unix>;alg="ed25519"
```

No es la base legacy `(request-target): post /ciconfig`, ni utiliza el encabezado
legacy `Signature: keyId=...,algorithm=...,headers=...,signature=...`.
Validar sólo la curva/algoritmo no prueba compatibilidad entre ambos formatos.

El perfil upstream no cubre método ni host como componentes separados. La
extensión exige POST y ruta exacta por política propia. No admite query,
reescrituras de ruta, componentes/parámetros adicionales o cabeceras duplicadas.
Es un verificador del perfil concreto, no un parser general de RFC 9421.
El proxy debe conservar ruta, cabeceras y cuerpo; TLS/ACL siguen siendo necesarios.
La frescura exige edad menor de 30 segundos y tolera hasta 2 segundos futuros.
No hay nonce ni garantía de un solo uso: cada reintento reconsulta al Wrapper.

## Prueba independiente y reproducción

`services/atlas-ci-config/tests/fixtures/generate/main.go` usa la dependencia Go
fijada en `go.mod`/`go.sum`. Invoca `httpsign.Client.Do`, sin construir manualmente
digest ni firmas RFC 9421, y captura la petición recibida por un servidor HTTP
loopback. No arranca el servidor Woodpecker ni contacta infraestructura.
La semilla Ed25519 42 es pública y exclusiva de pruebas.

Se conservó el vector anterior como interfaz de fixture y se amplió con cuatro
peticiones: POST normal, POST con Unicode/escapes HTML y configuración, query y
GET. Las cuatro firmas se comprueban criptográficamente; las dos últimas son
rechazadas por la política de entrada. También se rechazan cambios de clave,
expiración y la eliminación de un único LF del cuerpo. Un quinto vector usa una
firma Ed25519 válida con formato Cavage: se rechaza tanto solo como mezclado con
cabeceras RFC 9421. Las pruebas existentes de identidad, autorización, reintentos,
duplicación de cabeceras, límites y fallos del Wrapper se conservan.

Desde la raíz, con Go y Rust disponibles:

```sh
cd services/atlas-ci-config/tests/fixtures/generate
go run . > ../woodpecker-3.18.json
cd ../../../../..
cargo test --manifest-path services/atlas-ci-config/Cargo.toml --locked --offline -- --test-threads=1
```

La redirección del fixture debe escribir UTF-8 sin BOM (usar sh o PowerShell 7).
Cada generación tiene timestamps/firmas nuevos; las pruebas fijan el reloj al
`created` capturado. Las dependencias deben estar cacheadas para ejecutar offline.

Resultado: generación Go y suite Rust ejecutadas en contenedores `--network=none`;
**15 pruebas aprobadas (14 biblioteca/HTTP + 1 CLI), 0 fallidas o ignoradas**.
Compilación release con lockfile/offline y `cargo fmt --check` aprobados.
No se ejecutaron pipelines ni publicaciones reales. CI, modo exclusivo y
publicación protegida siguen deshabilitados; no hubo commits ni despliegues.
