"""Run: python -B -m unittest discover -s scripts/proofs/oci-channel -v"""
import copy
import io
import json
import os
from pathlib import Path
import tarfile
import tempfile
import unittest

from channel import AUDIENCE, MAX_BYTES, collect, digest, encode, validate_oci

RUN = "11111111-1111-4111-8111-111111111111"
PROJECT = "22222222-2222-4222-8222-222222222222"
STEP_UUID = "01KTESTCOLLECT00000000000000"
POD = "wp-" + STEP_UUID.lower()
NOW = 1800000000
HINTS = (RUN, 11, 7)


def oci(arch="arm64", variant="one", extra=None):
    config = encode({"os": "linux", "architecture": arch, "rootfs": {"type": "layers", "diff_ids": []}, "config": {"Labels": {"student-claim": variant}}})
    config_desc = {"mediaType": "application/vnd.oci.image.config.v1+json", "digest": digest(config), "size": len(config)}
    manifest = encode({"schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json", "config": config_desc, "layers": []})
    files = {
        "oci-layout": encode({"imageLayoutVersion": "1.0.0"}),
        "index.json": encode({"schemaVersion": 2, "manifests": [{"mediaType": "application/vnd.oci.image.manifest.v1+json", "digest": digest(manifest), "size": len(manifest), "platform": {"os": "linux", "architecture": arch}}]}),
        "blobs/sha256/" + digest(manifest)[7:]: manifest,
        "blobs/sha256/" + digest(config)[7:]: config,
    }
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w", format=tarfile.USTAR_FORMAT) as archive:
        for name, data in files.items():
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            archive.addfile(entry, io.BytesIO(data))
        if extra:
            archive.addfile(extra, io.BytesIO(b"x" * extra.size))
    return stream.getvalue()


class ControlPlane:
    """In-process mocks, NOT JWT verification, Kubernetes admission or real APIs.

Values use relevant 3.18 JSON field names. No student upload can set these objects
in production. Test mutations deliberately model adverse authoritative responses.
"""
    def __init__(self):
        self.calls = []
        self.revoked = False
        self.writer = False
        self.revoke_on_second_authorization = False
        self.auth_reads = 0
        self.review = {"authenticated": True, "audiences": [AUDIENCE], "user": {
            "username": "system:serviceaccount:atlas-ci:atlas-collector", "extra": {
                "authentication.kubernetes.io/pod-name": [POD],
                "authentication.kubernetes.io/pod-uid": ["fixture-pod-uid"],
            }}}
        self.approved_collector_containers = [{"name": "collector", "image": "example.invalid/collector@sha256:" + "b" * 64, "command": ["/usr/local/bin/atlas-collect", "--fixed-source=/atlas/output/image.tar"]}]
        self.pod_value = {"metadata": {"name": POD, "uid": "fixture-pod-uid", "labels": {"woodpecker-ci.org/task-uuid": "91"}}, "spec": {"serviceAccountName": "atlas-collector", "containers": copy.deepcopy(self.approved_collector_containers)}, "status": {"phase": "Running"}}
        self.a = {"contract_version": 2, "purpose": "publication", "run_id": RUN, "project_id": PROJECT,
                  "commit_sha": "a" * 40, "branch": "main", "repo_url": "https://github.com/team/app",
                  "woodpecker_repo_id": 11, "pipeline_id": 70, "pipeline_number": 7,
                  "woodpecker_url": "https://woodpecker.invalid", "registry": "https://registry.invalid",
                  "image_repository": "atlas/" + PROJECT, "image_tag": RUN, "platform": "linux/arm64",
                  "event": "manual", "expected_author": "atlas-service", "expected_message": f"MANUAL: atlas:{RUN} @ main",
                  "expires_at_unix": NOW + 60}
        self.repo = {"id": 11, "forge_url": self.a["repo_url"]}
        self.p = {"id": 70, "number": 7, "rerun_count": 0, "status": "running", "author": "atlas-service",
                  "commit": "a" * 40, "branch": "main", "event": "manual", "message": self.a["expected_message"],
                  "workflows": [{"id": 91, "pipeline_id": 70, "children": [
                      {"uuid": "checkout-fixture", "pipeline_id": 70, "name": "checkout-authorized-commit", "state": "success", "exit_code": 0},
                      {"uuid": "build-fixture", "pipeline_id": 70, "name": "build-arm64-oci", "state": "success", "exit_code": 0},
                      {"uuid": STEP_UUID, "pipeline_id": 70, "name": "collect-oci", "state": "running", "exit_code": 0}]}]}
        # Deliberately a small policy fixture, not a deployable Woodpecker pipeline.
        # Production needs complete centrally rendered config verification.
        self.approved_config = b"fixture-policy-v1: fixed checkout, build, collect; no user commands"
        self.observed_config = self.approved_config

    def token_review(self, token, audience):
        self.calls.append(("TokenReview", audience))
        return copy.deepcopy(self.review) if token == "fixture-pod-bound-token" and not self.revoked else {"authenticated": False}

    def pod(self, namespace, name):
        self.calls.append(("GET pod", namespace, name))
        if namespace != "atlas-ci" or name != POD:
            raise ValueError("unknown pod")
        return copy.deepcopy(self.pod_value)

    def authorization(self, run, purpose):
        self.calls.append(("GET authorization", run, purpose))
        self.auth_reads += 1
        if self.revoke_on_second_authorization and self.auth_reads >= 2:
            raise ValueError("authorization revoked")
        return copy.deepcopy(self.a)

    def pipeline(self, repo, number):
        self.calls.append(("GET pipeline", repo, number))
        return copy.deepcopy(self.p)

    def repository(self, repo):
        return copy.deepcopy(self.repo)

    def pipeline_config(self, repo, number):
        return self.observed_config

    def quiescent_workspace(self, collector_uid):
        self.calls.append(("LIST workspace users", collector_uid))
        return not self.writer


class ChannelTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="atlas-oci-proof-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.workspace = self.root / "workflow-volume"
        self.workspace.mkdir()
        self.source = self.workspace / "image.tar"
        self.source.write_bytes(oci())
        self.spool = self.root / "collector-private"
        self.api = ControlPlane()

    def collect(self, token="fixture-pod-bound-token", hints=HINTS):
        return collect(self.api, token, hints, self.source, self.spool, NOW)

    def reject(self, reason):
        with self.assertRaisesRegex(ValueError, reason):
            self.collect()
        self.assertFalse((self.spool / RUN).exists())

    def test_valid_oci_binds_current_pod_step_pipeline_and_publication_grant(self):
        receipt = self.collect()
        self.assertEqual(receipt["status"], "collected-not-published")
        self.assertEqual(receipt["artifact_digest"], digest(self.source.read_bytes()))
        self.assertEqual(receipt["manifest_digest"], validate_oci(self.source.read_bytes()))
        self.assertNotEqual(receipt["artifact_digest"], receipt["manifest_digest"])
        self.assertEqual(receipt["commit_sha"], self.api.a["commit_sha"])
        self.assertEqual(receipt["pod_uid"], "fixture-pod-uid")
        self.assertEqual(self.api.auth_reads, 2)
        self.assertTrue(all(c[2] == "publication" for c in self.api.calls if c[0] == "GET authorization"))

    def test_same_artifact_retry_is_idempotent(self):
        self.assertEqual(self.collect(), self.collect())

    def test_different_artifact_retry_never_overwrites(self):
        receipt = self.collect()
        self.source.write_bytes(oci(variant="different"))
        with self.assertRaisesRegex(ValueError, "conflicting retry"):
            self.collect()
        self.assertEqual(digest((self.spool / RUN / "image.tar").read_bytes()), receipt["artifact_digest"])

    def test_source_replaced_after_collection_does_not_change_private_copy(self):
        receipt = self.collect()
        self.source.write_bytes(b"student replacement")
        self.assertEqual(digest((self.spool / RUN / "image.tar").read_bytes()), receipt["artifact_digest"])

    def test_fake_workspace_provenance_and_environment_are_ignored(self):
        (self.workspace / "provenance.json").write_text(json.dumps({"commit_sha": "f" * 40, "image": "evil.invalid/target"}))
        before = os.environ.get("ATLAS_COMMIT_SHA")
        os.environ["ATLAS_COMMIT_SHA"] = "f" * 40
        try:
            self.assertEqual(self.collect()["commit_sha"], "a" * 40)
        finally:
            if before is None:
                os.environ.pop("ATLAS_COMMIT_SHA", None)
            else:
                os.environ["ATLAS_COMMIT_SHA"] = before

    def test_untrusted_token_and_cross_run_hint(self):
        for token, hints in [("student-token", HINTS), ("fixture-pod-bound-token", (PROJECT, 11, 7)), ("fixture-pod-bound-token", (RUN, 12, 7))]:
            with self.subTest(token=token, hints=hints), self.assertRaises(ValueError):
                self.collect(token, hints)
        self.assertFalse(self.spool.exists())

    def test_wrong_audience_service_account_revoked_or_recreated_pod(self):
        for mutate in [
            lambda a: a.review.update(audiences=["wrong"]),
            lambda a: a.review["user"].update(username="system:serviceaccount:atlas-ci:builder"),
            lambda a: setattr(a, "revoked", True),
            lambda a: a.pod_value["metadata"].update(uid="replacement-uid"),
            lambda a: a.pod_value["metadata"].update(deletionTimestamp="now"),
        ]:
            self.api = ControlPlane()
            mutate(self.api)
            with self.subTest(mutate=mutate), self.assertRaises(ValueError):
                self.collect()

    def test_current_workflow_and_step_uuid_required_even_with_copied_labels(self):
        self.api.p["workflows"][0]["children"][2]["uuid"] = "different-attempt"
        self.reject("current step")

    def test_rerun_and_wrong_sha_author_ids_destination_expiry_rejected(self):
        for section, field, value in [
            ("p", "rerun_count", 1), ("p", "status", "killed"), ("p", "commit", "f" * 40),
            ("p", "author", "student"), ("p", "id", 71), ("a", "purpose", "configuration"),
            ("a", "expires_at_unix", NOW), ("a", "registry", "https://evil.invalid"),
            ("a", "image_tag", PROJECT), ("a", "image_repository", "atlas/other"),
        ]:
            self.api = ControlPlane()
            getattr(self.api, section)[field] = value
            with self.subTest(section=section, field=field), self.assertRaises(ValueError):
                self.collect()

    def test_failed_build_parallel_writer_and_unmanaged_config_rejected(self):
        for mutate in [
            lambda a: a.p["workflows"][0]["children"][1].update(state="running"),
            lambda a: setattr(a, "writer", True),
            lambda a: setattr(a, "observed_config", b"student YAML"),
            lambda a: a.pod_value["spec"]["containers"][0].update(image="student:latest"),
        ]:
            self.api = ControlPlane()
            mutate(self.api)
            with self.subTest(mutate=mutate), self.assertRaises(ValueError):
                self.collect()

    def test_revocation_during_copy_prevents_sealing(self):
        self.api.revoke_on_second_authorization = True
        self.reject("revoked")

    def test_amd64_and_corrupt_blob_rejected(self):
        self.source.write_bytes(oci(arch="amd64"))
        self.reject("not ARM64")
        self.source.write_bytes(oci().replace(b'"student-claim":"one"', b'"student-claim":"two"'))
        self.reject("blob digest")

    def test_tar_path_traversal_symlink_and_duplicate_rejected(self):
        for name, kind in [("../escape", tarfile.REGTYPE), ("index.json", tarfile.SYMTYPE), ("index.json", tarfile.REGTYPE)]:
            entry = tarfile.TarInfo(name)
            entry.type = kind
            entry.linkname = "../../escape" if kind == tarfile.SYMTYPE else ""
            self.source.write_bytes(oci(extra=entry))
            with self.subTest(name=name, kind=kind), self.assertRaises(ValueError):
                self.collect()
        self.assertFalse((self.root / "escape").exists())

    def test_hardlink_and_oversize_source_rejected(self):
        os.link(self.source, self.workspace / "alias.tar")
        self.reject("exclusive regular")
        (self.workspace / "alias.tar").unlink()
        self.source.write_bytes(b"x" * (MAX_BYTES + 1))
        self.reject("too large")

    def test_sealed_artifact_tampering_detected_on_retry(self):
        self.collect()
        (self.spool / RUN / "image.tar").write_bytes(b"tampered private storage")
        with self.assertRaisesRegex(ValueError, "sealed artifact changed"):
            self.collect()

    @unittest.skipUnless(os.name == "posix", "requires Linux filesystem/process isolation")
    def test_source_symlink_is_rejected(self):
        original = self.workspace / "original.tar"
        self.source.rename(original)
        self.source.symlink_to(original)
        self.reject("symlink path")

    @unittest.skipUnless(os.name == "posix" and getattr(os, "geteuid", lambda: 1)() == 0, "run in the documented disposable Linux container")
    def test_separate_uid_can_change_workspace_but_cannot_access_private_spool(self):
        receipt = self.collect()
        self.root.chmod(0o755)
        self.workspace.chmod(0o777)
        self.source.chmod(0o666)
        pid = os.fork()
        if pid == 0:
            try:
                os.setgroups([])
                os.setgid(65534)
                os.setuid(65534)
                self.source.write_bytes(b"student controls workspace after handoff")
                for path in [self.spool / RUN / "image.tar", self.spool / RUN / "receipt.json"]:
                    try:
                        path.read_bytes()
                    except PermissionError:
                        pass
                    else:
                        os._exit(10)
                    try:
                        path.write_bytes(b"overwrite")
                    except PermissionError:
                        pass
                    else:
                        os._exit(11)
                os._exit(0)
            except Exception:
                os._exit(12)
        _, status = os.waitpid(pid, 0)
        self.assertEqual(os.waitstatus_to_exitcode(status), 0)
        self.assertEqual(digest((self.spool / RUN / "image.tar").read_bytes()), receipt["artifact_digest"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
