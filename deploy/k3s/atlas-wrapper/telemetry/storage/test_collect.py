from datetime import datetime, timezone
import unittest

from collect import PROJECT_NAMESPACES, project_readings


GENERAL, PILOT = PROJECT_NAMESPACES


def resource(kind, uid, parent=None, node=None):
    data = {"kind": kind, "metadata": {"uid": uid}}
    if parent:
        data["metadata"]["ownerReferences"] = [
            {"kind": parent[0], "uid": parent[1], "controller": parent[0] != "KuberoApp"}
        ]
    if node:
        data["spec"] = {"nodeName": node}
        data["status"] = {"phase": "Running"}
    return data


def sample(uid, used, time, namespace=GENERAL):
    return {"podRef": {"uid": uid, "namespace": namespace},
            "ephemeral-storage": {"time": time, "usedBytes": used}}


class ProjectReadingsTest(unittest.TestCase):
    now = datetime(2026, 12, 17, 15, tzinfo=timezone.utc)

    def setUp(self):
        self.items = [
            resource("KuberoApp", "app"),
            resource("Deployment", "deployment", ("KuberoApp", "app")),
            resource("ReplicaSet", "replicaset", ("Deployment", "deployment")),
            resource("Pod", "pod-1", ("ReplicaSet", "replicaset"), "k3s-maia"),
            resource("Pod", "pod-2", ("ReplicaSet", "replicaset"), "k3s-hyas"),
            resource("Pod", "unrelated", ("ReplicaSet", "unrelated-rs"), "k3s-hyas"),
        ]
        self.summaries = {
            "k3s-maia": {"pods": [sample("pod-1", 0, "2026-12-17T14:59:40Z")]},
            "k3s-hyas": {"pods": [sample("pod-2", 8192, "2026-12-17T14:59:50Z"),
                                  sample("unrelated", 4096, "2026-12-17T14:59:40Z")]},
        }

    def test_sums_replicas_using_owner_uids_and_keeps_oldest_timestamp(self):
        self.assertEqual(project_readings(self.items, self.summaries, GENERAL, self.now), {
            "app": {"used_bytes": 8192, "observed_at": "2026-12-17T14:59:40+00:00"},
        })

    def test_does_not_publish_a_partial_or_stale_total(self):
        for reading in [None, sample("pod-2", 512, "2026-12-17T14:55:00Z"),
                        sample("pod-2", 512, "2026-12-17T14:59:50Z", "other-namespace")]:
            self.summaries["k3s-hyas"]["pods"] = [reading] if reading else []
            self.assertEqual(project_readings(self.items, self.summaries, GENERAL, self.now), {})

    def test_measures_the_pilot_without_mixing_samples_from_the_general_namespace(self):
        summaries = {
            "k3s-maia": {"pods": [sample("pod-1", 4096, "2026-12-17T14:59:40Z", PILOT)]},
            "k3s-hyas": {"pods": [sample("pod-2", 8192, "2026-12-17T14:59:50Z", PILOT),
                                  sample("pod-2", 123456, "2026-12-17T14:59:50Z", GENERAL)]},
        }
        self.assertEqual(project_readings(self.items, summaries, PILOT, self.now), {
            "app": {"used_bytes": 12288, "observed_at": "2026-12-17T14:59:40+00:00"},
        })
        self.assertEqual(project_readings(self.items, summaries, GENERAL, self.now), {})


if __name__ == "__main__":
    unittest.main()
