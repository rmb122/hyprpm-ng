#!/usr/bin/env python3
"""Deterministic stand-ins for the desktop and header toolchain, not for Git."""
import json
import os
from pathlib import Path
import sys
import socket

root = Path(os.environ["HYPRPM_TEST_ROOT"])
name = Path(sys.argv[0]).name
args = sys.argv[1:]


def read(name, default=None):
    path = root / name
    return json.loads(path.read_text()) if path.exists() else default


if name == "Hyprland":
    print("[proxychains] diagnostic on stderr", file=sys.stderr)
    print(json.dumps(read("installed.json")))
elif name == "pkg-config":
    if "--variable=pcfiledir" in args:
        print(root / "headers/lib/pkgconfig")
    else:
        print('-I"' + str(root / "headers/include") + '"')
elif name in ("c++", "cc"):
    if "--version" in args:
        print("fixture compiler 1")
    elif "-M" in args:
        files = [Path(args[-1]), root / "headers/include/hyprland/src/plugins/../version.h",
                 root / "headers/include/hyprland/src/plugins/PluginAPI.hpp",
                 root / "headers/include/hyprland/src/extra.hpp"]
        print("probe: " + " ".join(str(p).replace(" ", "\\ ") for p in files))
    elif "-dM" in args:
        definitions = {"GIT_COMMIT_HASH": (root / "header-commit").read_text().strip(),
                       "AQUAMARINE_VERSION": "0.16.0", "HYPRUTILS_VERSION": "0.14.4",
                       "HYPRGRAPHICS_VERSION": "0.7.0", "HYPRCURSOR_VERSION": "0.1.14",
                       "HYPRLANG_VERSION": "0.6.8"}
        for key, value in definitions.items():
            print("#define " + key + " " + json.dumps(value))
    else:
        sys.exit("unexpected compiler call: " + repr(args))
elif name == "hyprctl":
    with (root / "ipc.jsonl").open("a") as log:
        log.write(json.dumps(args) + "\n")
    live = read("live.json", [])
    if args == ["-j", "version"]:
        if (root / "fail-version").exists():
            print("fixture IPC socket is unavailable")
            sys.exit(4)
        print(json.dumps(read("running.json")))
    elif args == ["-j", "plugin", "list"]:
        failure = root / "fail-next-list"
        if failure.exists():
            failure.unlink()
            sys.exit("fixture temporarily lost IPC verification")
        print(json.dumps([{k: p[k] for k in ("name", "handle")} for p in live]))
    elif args[0] == "notify":
        print("notification rejected" if (root / "fail-notify").exists() else "ok")
    elif args[0] == "plugin":
        # Mirror hyprctl's wire encoding rather than preserving Python argv boundaries.
        address = Path(os.environ["XDG_RUNTIME_DIR"]) / "hypr" / os.environ["HYPRLAND_INSTANCE_SIGNATURE"] / ".socket.sock"
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(5)
            client.connect(str(address))
            client.sendall(("/" + " ".join(args)).encode())
            reply = b""
            while chunk := client.recv(4096):
                reply += chunk
            print(reply.decode())
    else:
        sys.exit("unexpected hyprctl call: " + repr(args))
else:
    sys.exit("unexpected fixture executable: " + name)
