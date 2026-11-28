"""Small socket1 peer with Hyprland's space-delimited plugin command format."""
import json
import os
from pathlib import Path
import socket
import threading
import time

root = Path(os.environ["HYPRPM_TEST_ROOT"])
address = Path(os.environ["XDG_RUNTIME_DIR"]) / "hypr" / os.environ["HYPRLAND_INSTANCE_SIGNATURE"] / ".socket.sock"
address.parent.mkdir(parents=True, exist_ok=True)
lock = threading.Lock()


def read(name, default=None):
    path = root / name
    return json.loads(path.read_text()) if path.exists() else default


def write(name, value):
    temporary = root / (name + ".tmp")
    temporary.write_text(json.dumps(value))
    temporary.replace(root / name)


def handle(connection):
    with connection:
        wire = connection.recv(4096).decode()
        args = [s for s in wire.removeprefix("/").split(" ") if s]
        with (root / "ipc.jsonl").open("a") as log:
            log.write(json.dumps(args) + "\n")
        try:
            operation, path = args[1], args[2]
            if operation == "load":
                plugin = json.loads(Path(path).read_text())
                gate = plugin.get("gate")
                if gate:
                    (root / ("waiting-" + gate)).touch()
                    while not (root / gate).exists() and not (root / (gate + ".deny")).exists():
                        time.sleep(0.02)
                with lock:
                    if plugin.get("fail") or (gate and (root / (gate + ".deny")).exists()):
                        reply = "user denied" if gate else "fixture rejected plugin"
                    else:
                        counter = read("counter.json", 0) + 1
                        write("counter.json", counter)
                        live = read("live.json", [])
                        live.append({"name": plugin["name"], "handle": str(counter), "path": path})
                        write("live.json", live)
                        reply = "ok"
                    if gate:
                        (root / ("resolved-" + gate)).touch()
            elif operation == "unload":
                with lock:
                    live = read("live.json", [])
                    remaining = [p for p in live if p["path"] != path]
                    reply = "ok" if len(remaining) != len(live) else "plugin not loaded"
                    write("live.json", remaining)
                    failure = root / "fail-list-after-unload"
                    if failure.exists():
                        failure.unlink()
                        (root / "fail-next-list").touch()
            else:
                reply = "unknown opt"
        except (OSError, IndexError, ValueError) as error:
            reply = "plugin rejected: " + str(error)
        try:
            connection.sendall(reply.encode())
        except BrokenPipeError:
            pass


with socket.socket(socket.AF_UNIX) as server:
    server.bind(str(address))
    server.listen()
    (root / "server-ready").touch()
    while True:
        connection, _ = server.accept()
        threading.Thread(target=handle, args=(connection,), daemon=True).start()
