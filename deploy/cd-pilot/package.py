"""Create a source-only transfer kit, never collecting the worktree recursively."""
import gzip
import hashlib
import io
from pathlib import Path
import subprocess
import tarfile

if __name__ == "__main__":
    ops = Path(__file__).resolve().parent
    root = ops.parents[1]
    out = root / ".local" / "transfer-cd"
    out.mkdir(parents=True, exist_ok=True)
    files = {name: (ops / name).read_bytes() for name in
             ("README.md","rollout.py","wrapper.py","migrations.py","build.sh","access.sh","app-account.yaml",
              "writer-rbac.yaml","writer-token.sh")}
    backend = root / "backend"
    inputs = [backend / p for p in ("Cargo.toml","Cargo.lock","Dockerfile",".dockerignore")]
    inputs += sorted((backend/"src").rglob("*.rs")) + sorted((backend/"migrations").glob("*.sql"))
    files.update({p.relative_to(root).as_posix(): p.read_bytes() for p in inputs})
    target = root / "deploy/k3s/atlas-wrapper/observer/targets/atlas-cd-piloto-production"
    files["observer.yaml"] = subprocess.check_output(["kubectl","kustomize",str(target)])
    package = out / "atlas-cd-piloto.tar.gz"
    with package.open("wb") as raw, gzip.GzipFile(filename="",mode="wb",fileobj=raw,mtime=0) as gz, tarfile.open(fileobj=gz,mode="w") as archive:
        for name, data in sorted(files.items()):
            data = data.replace(b"\r\n", b"\n")
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            entry.mode = 0o700 if name.endswith(".sh") else 0o600
            archive.addfile(entry, io.BytesIO(data))
    with tarfile.open(package) as archive:
        assert set(archive.getnames()) == set(files)
        for entry in archive:
            assert entry.isfile()
            assert archive.extractfile(entry).read() == files[entry.name].replace(b"\r\n",b"\n")
    sha = hashlib.sha256(package.read_bytes()).hexdigest()
    (out/(package.name+".sha256")).write_bytes(f"{sha}  {package.name}\n".encode())
    print(package, package.stat().st_size, "bytes;", len(files), "files;", sha)
