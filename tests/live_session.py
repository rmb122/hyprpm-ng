#!/usr/bin/env python3
"""Validate startup against a temporary nested Hyprland using already-built artifacts.

Usage: python3 tests/live_session.py target/real-validation target/debug/hyprpm-ng
The state root must contain config/, cache/, and data/ from an isolated update
of examples/config.toml. This is intentionally not part of cargo test.
"""
import argparse
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("state_root", type=Path)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--permission-delay", type=float, default=0,
                        help="simulate a delayed approval dialog inside the test compositor")
    args = parser.parse_args()
    root = args.state_root.resolve()
    binary = args.binary.resolve()
    parent = Path(os.environ["WAYLAND_DISPLAY"])
    if not parent.is_absolute():
        parent = Path(os.environ["XDG_RUNTIME_DIR"]) / parent
    nest = Path(tempfile.mkdtemp(prefix="session-", dir=root))
    print("Session logs:", nest, flush=True)
    # A short runtime directory is required by the Unix socket path length limit.
    with tempfile.TemporaryDirectory(prefix="hpng-", dir="/tmp") as directory:
        runtime = Path(directory)
        env = os.environ.copy()
        for name, folder in (("XDG_CONFIG_HOME", "config"), ("XDG_CACHE_HOME", "cache"), ("XDG_DATA_HOME", "data")):
            env[name] = str(root / folder)
        env.update({
            "XDG_RUNTIME_DIR": str(runtime), "WAYLAND_DISPLAY": str(parent),
            # Force a failed seatd connection so only the nested Wayland backend can start.
            "LIBSEAT_BACKEND": "seatd", "SEATD_SOCK": str(runtime / "no-seatd.sock"),
            "AQ_DRM_DEVICES": str(runtime / "no-drm-device"),
            "HYPRLAND_NO_SD_VARS": "1", "HYPRLAND_NO_SD_NOTIFY": "1",
            "HYPRLAND_NO_SD_TARGET": "1", "HYPRLAND_NO_CRASHREPORTER": "1",
        })
        env.pop("HYPRLAND_INSTANCE_SIGNATURE", None)
        if args.permission_delay:
            dialogs = nest / "bin"
            dialogs.mkdir()
            dialog = dialogs / "hyprland-dialog"
            dialog.write_text(
                "#!/usr/bin/env python3\nimport sys,time\n"
                "choices = sys.argv[sys.argv.index('--buttons') + 1].split(';')\n"
                f"time.sleep({args.permission_delay!r})\n"
                f"with open({str(nest / 'approvals')!r}, 'a') as log: log.write('approved\\n')\n"
                "print(choices[-1], flush=True)\n"
            )
            dialog.chmod(0o755)
            env["PATH"] = str(dialogs) + os.pathsep + env["PATH"]
        startup = nest / "start-session.sh"
        startup.write_text('#!/bin/sh\nprintf "started\\n" >> ' + shlex.quote(str(nest / "starts")) + "\n")
        startup.chmod(0o755)
        command = (shlex.quote(str(binary)) + " reload -n > "
                   + shlex.quote(str(nest / "reload.log"))
                   + ' 2>&1; printf \'%s\\n\' "$?" > '
                   + shlex.quote(str(nest / "reload-exit")))
        config = nest / "test.lua"
        config.write_text(
            'hl.config({ ecosystem = { enforce_permissions = '
            + ("true" if args.permission_delay else "false") + ' } })\n'
            'hl.monitor({output = "", mode = "1280x720@60", position = "auto", scale = 1})\n'
            'hl.on("hyprland.start", function()\n'
            '    hl.exec_cmd(' + json.dumps(command) + ')\n'
            '    hl.exec_cmd(' + json.dumps(shlex.quote(str(startup))) + ')\n'
            'end)\n'
            'if hl.plugin.hy3 and hl.plugin.hyprbars then\n'
            '    hl.config({plugin = {hyprbars = {bar_height = 19}}})\n'
            'end\n'
        )
        with (nest / "compositor.log").open("w") as log:
            child = subprocess.Popen(["Hyprland", "--config", str(config)], env=env, stdout=log, stderr=subprocess.STDOUT)
            try:
                deadline = time.monotonic() + 25 + 2 * args.permission_delay
                while time.monotonic() < deadline:
                    if child.poll() is not None:
                        raise RuntimeError(f"Nested compositor exited with {child.returncode}")
                    reload_log = nest / "reload.log"
                    if reload_log.exists() and "Error:" in reload_log.read_text():
                        raise RuntimeError(reload_log.read_text())
                    sockets = list((runtime / "hypr").glob("*/.socket.sock"))
                    if sockets:
                        check_env = env | {"HYPRLAND_INSTANCE_SIGNATURE": sockets[0].parent.name}
                        result = subprocess.run(["hyprctl", "-j", "plugin", "list"], env=check_env, capture_output=True, text=True, timeout=4)
                        try:
                            plugins = json.loads(result.stdout)
                        except ValueError:
                            plugins = []
                        if {p["name"] for p in plugins} == {"hy3", "hyprbars"}:
                            result = subprocess.run(["hyprctl", "-j", "getoption", "plugin:hyprbars:bar_height"], env=check_env, capture_output=True, text=True, timeout=4)
                            finished = nest / "reload-exit"
                            if (result.returncode == 0 and json.loads(result.stdout).get("int") == 19
                                    and finished.exists() and finished.read_text().strip() == "0"):
                                break
                    time.sleep(0.1)
                else:
                    raise RuntimeError("Startup did not load and configure both plugins")
                handles = {p["name"]: p["handle"] for p in plugins}
                result = subprocess.run([str(binary), "reload", "-n"], env=check_env, capture_output=True, text=True, timeout=10)
                if result.returncode or "Warning:" in result.stderr:
                    raise RuntimeError(result.stdout + result.stderr)
                subprocess.run(["hyprctl", "reload"], env=check_env, capture_output=True, check=True, timeout=4)
                time.sleep(0.5)
                plugins = json.loads(subprocess.check_output(["hyprctl", "-j", "plugin", "list"], env=check_env, text=True, timeout=4))
                assert handles == {p["name"]: p["handle"] for p in plugins}, "Repeated reload changed handles"
                assert (nest / "starts").read_text().splitlines() == ["started"], "Startup command ran more than once"
                assert "Warning:" not in (nest / "reload.log").read_text(), "Startup notification failed"
                if args.permission_delay:
                    assert (nest / "approvals").read_text().splitlines() == ["approved", "approved"]
                print("PASS: startup loads both plugins, plugin configuration applies, notifications succeed, reload is idempotent, and the session script runs once.", flush=True)
                print((nest / "reload.log").read_text(), flush=True)
            finally:
                if child.poll() is None:
                    child.terminate()
                    try:
                        child.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        child.kill()
                        child.wait(timeout=5)
                for state_file in (runtime / "hyprpm-ng").glob("*.json"):
                    alias_dir = json.loads(state_file.read_text()).get("ipc_directory")
                    if alias_dir and Path(alias_dir).parent == Path("/tmp") and Path(alias_dir).name.startswith("hyprpm-ng-ipc-"):
                        shutil.rmtree(alias_dir)


if __name__ == "__main__":
    main()
