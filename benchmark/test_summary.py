import pathlib, subprocess, sys, tempfile, unittest

SCRIPT = pathlib.Path(__file__).with_name("summary.py")

def run(rows):
    with tempfile.TemporaryDirectory() as d:
        f = pathlib.Path(d, "latency.csv")
        f.write_text("event_ms,set_ms,frame_ms\n" + "".join(r + "\n" for r in rows))
        return subprocess.run([sys.executable, SCRIPT, f], capture_output=True, text=True)

class Summary(unittest.TestCase):
    def test_fast_run_passes(self):
        r = run(["0,1.0,5.0"] * 200)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("200 presses", r.stdout)

    def test_slow_volume_fails(self):
        self.assertEqual(run(["0,1.0,5.0"] * 180 + ["16,20.0,40.0"] * 20).returncode, 1)

    def test_slow_frame_fails(self):
        self.assertEqual(run(["0,1.0,5.0"] * 180 + ["0,1.0,120.0"] * 20).returncode, 1)

    def test_a_few_outliers_are_allowed(self):
        self.assertEqual(run(["0,1.0,5.0"] * 195 + ["0,1.0,300.0"] * 5).returncode, 0)

    def test_no_data_is_a_failure(self):
        self.assertEqual(run([]).returncode, 1)

if __name__ == "__main__":
    unittest.main()
