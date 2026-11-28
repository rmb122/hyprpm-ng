"""A build with a descendant process, used to exercise interruption cleanup."""
import os
from pathlib import Path
import signal
import subprocess
import sys

child = subprocess.Popen(["sleep", "60"])


def stop(signum, frame):
    child.wait(timeout=3)
    sys.exit(1)


signal.signal(signal.SIGTERM, stop)
Path(os.environ["HYPRPM_TEST_ROOT"], "build-child").write_text(str(child.pid))
child.wait()
