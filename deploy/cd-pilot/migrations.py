"""Match deployed SQLx checksums in the extracted build context. No database writes."""
import hashlib
from pathlib import Path
import sys

if __name__ == "__main__":
    for row in Path(sys.argv[1]).read_text(encoding="utf-8-sig").splitlines():
        version, digest = row.split()
        files = list(Path("backend/migrations").glob(f"{int(version):03d}_*.sql"))
        if len(files) != 1:
            sys.exit(f"Migración instalada {version} desconocida; detener")
        file = files[0]
        data = file.read_bytes()
        lf = data.replace(b"\r\n", b"\n")
        match = next((v for v in [data, lf, lf.replace(b"\n", b"\r\n")] if hashlib.sha384(v).hexdigest() == digest), None)
        if match is None:
            sys.exit(f"Contenido distinto en migración {version}; detener")
        if match != data:
            file.write_bytes(match)
            print("Final de línea compatible en la copia de construcción:", file.name)
