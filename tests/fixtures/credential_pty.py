"""Exercise a real git credential prompt under a controlling pseudo-terminal."""
import errno
import os
from pathlib import Path
import pty
import select
import signal
import subprocess
import sys
import termios
import time

binary, mode = sys.argv[1:]
pid, master = pty.fork()
if pid == 0:
    env = os.environ.copy()
    if mode == "interrupt":
        env["CXXFLAGS"] = "-DPTY_INTERRUPT_TEST"
    result = subprocess.run([binary, "update"], env=env)
    assert os.tcgetpgrp(0) == os.getpgrp(), "foreground terminal was not restored"
    assert termios.tcgetattr(0)[3] & termios.ECHO, "terminal echo was not restored"
    assert (result.returncode == 0) == (mode == "complete")
    print("\nPTY_VALIDATED", flush=True)
    os._exit(0)


def descendants(process):
    try:
        children = Path(f"/proc/{process}/task/{process}/children").read_text().split()
    except OSError:
        return []
    return [p for child in children for p in [*descendants(int(child)), int(child)]]


output = b""
username = password = False
status = None
try:
    deadline = time.monotonic() + 12
    while time.monotonic() < deadline:
        ready, _, _ = select.select([master], [], [], 0.1)
        if ready:
            try:
                output += os.read(master, 65536)
            except OSError as error:
                if error.errno != errno.EIO:
                    raise
        if not username and b"Username for" in output:
            os.write(master, b"test-user\n" if mode == "complete" else b"\x03")
            username = True
        if mode == "complete" and not password and b"Password for" in output:
            assert not termios.tcgetattr(master)[3] & termios.ECHO
            os.write(master, b"dummy-password\n")
            password = True
        waited, result = os.waitpid(pid, os.WNOHANG)
        if waited:
            status = result
            break
    assert status is not None, "credential prompt hung in a background process group"
    assert os.waitstatus_to_exitcode(status) == 0, output.decode(errors="replace")
    assert b"PTY_VALIDATED" in output, output.decode(errors="replace")
    assert username and (password or mode == "interrupt")
    print("PASS: real Git credential input, terminal restoration, mode=" + mode)
finally:
    if status is None:
        for child in [*descendants(pid), pid]:
            try:
                os.kill(child, signal.SIGKILL)
            except ProcessLookupError:
                pass
        os.waitpid(pid, 0)
    os.close(master)
