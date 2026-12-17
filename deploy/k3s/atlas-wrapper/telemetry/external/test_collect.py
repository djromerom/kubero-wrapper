import unittest
from collect import NoReading, filesystem

SAMPLE = '''# TYPE node_filesystem_size_bytes gauge
node_filesystem_size_bytes{device="/dev/mapper/v1",fstype="btrfs",mountpoint="/volume1"} 1.1983617261568e+13
node_filesystem_avail_bytes{device="/dev/mapper/v1",fstype="btrfs",mountpoint="/volume1"} 1.1982e+13
node_filesystem_size_bytes{device="/dev/x",fstype="ext4",mountpoint="/"} 100
node_filesystem_avail_bytes{device="/dev/x",fstype="ext4",mountpoint="/"} 40
node_filesystem_size_bytes{device="/dev/y",fstype="ext4",mountpoint="/vol\\"x"} 5
'''


class FilesystemTest(unittest.TestCase):
    def test_reads_the_configured_mountpoint(self):
        used, capacity = filesystem(SAMPLE, "/volume1")
        self.assertEqual(capacity, 11983617261568)
        self.assertEqual(used, 11983617261568 - 11982000000000)
        self.assertEqual(filesystem(SAMPLE, "/"), (60, 100))

    def test_rejects_missing_or_inconsistent_readings(self):
        self.assertRaises(NoReading, filesystem, SAMPLE, "/otro")
        self.assertRaises(NoReading, filesystem, SAMPLE, '/vol"x')
        broken = SAMPLE.replace(" 40\n", " 400\n")
        self.assertRaises(NoReading, filesystem, broken, "/")


if __name__ == "__main__":
    unittest.main()
