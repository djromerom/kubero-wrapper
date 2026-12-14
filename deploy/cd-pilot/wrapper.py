"""Use the Atlas API through a loopback-only kubectl port-forward on the Atlas node."""
import getpass
import json
import os
import sys
import time
import uuid
from urllib import request, error


class NoRedirect(request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


client = request.build_opener(request.ProxyHandler({}), NoRedirect())
base = "http://127.0.0.1:18300/api"
token = None


def call(path, method="GET", body=None):
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = "Bearer " + token
    req = request.Request(base + path, headers=headers, method=method,
                          data=json.dumps(body).encode() if body is not None else None)
    try:
        with client.open(req, timeout=60) as resp:
            raw = resp.read()
            return json.loads(raw) if raw else {"http": resp.status}
    except error.HTTPError as exc:
        try:
            msg = json.loads(exc.read(4096)).get("error")
        except ValueError:
            msg = None
        raise SystemExit(f"HTTP {exc.code}: {msg or 'operación rechazada'}") from None


if __name__ == "__main__":
    if sys.argv[1:] not in (["projects"], ["pipeline"], ["deploy"], ["watch"]):
        sys.exit("Uso: python3 wrapper.py projects|pipeline|deploy|watch")
    action = sys.argv[1]
    token = call("/auth/login", "POST", {"email": input("Correo Atlas: "), "password": getpass.getpass("Contraseña Atlas: ")})["token"]
    if action == "projects":
        for p in call("/admin/projects"):
            if not p.get("domain") and p.get("ci_managed") and p.get("status") == "pending":
                print(p["id"], p["name"])
        sys.exit()
    project = str(uuid.UUID(os.environ["PROJECT"]))
    if action in ("pipeline", "deploy"):
        print(call(f"/admin/projects/{project}/cd-pilot/{action}", "POST"))
    else:
        for _ in range(52):
            status = call(f"/projects/{project}/deployment-status")
            dep = status.get("deployment") or {}
            print(dep.get("status"), dep.get("message"), flush=True)
            if dep.get("source") != "nas_pilot":
                sys.exit("Aún no hay intento NAS del piloto")
            if dep["status"] == "available" and status["domain"] == "piloto-cd.atlasfy.site":
                print("https://" + status["domain"])
                sys.exit()
            if dep["status"] in ("blocked","failed","superseded"):
                sys.exit(1)
            time.sleep(15)
        sys.exit("El piloto aún no está verificado")
