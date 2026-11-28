# hyprpm-ng

A declarative Hyprland plugin manager. It reuses installed headers, fetches
plugin revisions into a persistent Git cache, and separates building plugins
from loading them into a running desktop.

## Requirements

- Linux, Rust/Cargo to build this tool, and a current Hyprland installation
  providing `Hyprland --version-json` and `hyprctl`.
- Matching Hyprland development headers and a working `hyprland.pc` for
  `pkg-config`.
- Git and a C++23 compiler. Each plugin may require additional build tools
  such as CMake or Make.

The first version targets conventional Linux installations. It does not
download Hyprland sources, provide a Nix build environment, or read another
plugin manager's state. Plugin source incompatibilities remain build errors.

## Installation and configuration

```sh
cargo install --path . --locked
```

Ensure the installed executable is on the PATH inherited by Hyprland.
Create `~/.config/hyprpm-ng/config.toml` (or use `$XDG_CONFIG_HOME`):

```toml
[repositories.hy3]
url = "https://github.com/outfoxxed/hy3"
plugins = ["hy3"]

[repositories.official]
url = "https://github.com/hyprwm/hyprland-plugins"
plugins = ["hyprbars"]
```

Only the listed plugins are built and loaded. A repository may also specify
`rev = "<branch, tag, or commit>"`. An explicit revision overrides the
manifest's `commit_pins`. Without an explicit revision, the tool reads pins
from the default branch and selects the pin matching the installed Hyprland
commit; if none matches, it builds the default branch. Build commands always
come from the selected revision's `hyprpm.toml`.

Configured repositories supply executable build commands. Use repositories
you trust, just as you would when building their plugins manually.

## Usage

```sh
hyprpm-ng update
hyprpm-ng status
hyprpm-ng reload -n
```

`update` preprocesses the headers selected by `pkg-config` and checks their
commit and dependency versions using the ABI formula in Hyprland's
`PluginAPI.hpp`. The header also introduces compositor globals, so its ABI
function cannot be linked into a standalone check. A future change to the ABI
formula will produce a visible mismatch instead of bypassing validation.
The tool prints the resolved header path, then
fetches and builds the selected plugins. It reuses artifacts when source,
headers, compiler identity, and compiler flags have not changed. Git and build
output are shown immediately, and a nonzero build exit status always fails the
update, even if an output file exists.

All selected plugins must succeed before a new snapshot is published. A
failed update leaves the previous snapshot and running plugins intact.
Reusable cache indexes are only published after checking the build environment
again. The cache fingerprint includes the contents of every dependency in the
compiler's header probe, not just version metadata or the ABI identifier.
Ctrl-C stops the operation's child processes without publishing a snapshot.

`reload` applies the last successful snapshot, not unbuilt changes in the
configuration. After removing a plugin from the configuration, run `update`
and then `reload` to unload it. A snapshot that is already loaded is a no-op.
The tool only unloads plugins it recorded loading in the same Hyprland
instance; an externally loaded plugin with the same name is reported as a
conflict.

If installed Hyprland has been upgraded but the current session is still old,
`reload` refuses to load artifacts with a different ABI before unloading any
plugin. It checks IPC replies and the resulting plugin list. If a change
fails, it attempts to restore the previous plugin set and reports whether
recovery succeeded. In-process plugin loading cannot be made crash-proof or
fully transactional.

Plugin operations talk to Hyprland's IPC socket directly and wait for the
permission dialog's final reply, without hyprctl's five-second receive timeout.
If the connection is lost or the operation is interrupted after submitting a
load, its pending record is retained. Complete the prompt and run `reload`
again to reconcile a newly loaded plugin; the tool will not resend an unresolved
request or report a completed rollback while that request may still run.
Unverifiable requests remain pending until loading can be confirmed or that
Hyprland instance ends.

`status` checks installed headers and reports the snapshot, source commits,
artifact integrity, configuration changes, and the actual session. Header
checks preprocess a small temporary C++ probe, including during `status`.

### Start with Hyprland

```lua
hl.on("hyprland.start", function()
    hl.exec_cmd("hyprpm-ng reload -n")
    hl.exec_cmd(cfg .. "/start-session.sh")
end)
```

These two commands start independently. `reload` uses the inherited
`HYPRLAND_INSTANCE_SIGNATURE` and `XDG_RUNTIME_DIR`; it needs neither a
terminal nor a separate notification daemon. It never fetches sources or
compiles during login. Hyprland's one-time start event prevents subsequent
plugin-triggered configuration reloads from relaunching the startup commands.

`-n` / `--notify` adds a success notification. Reload errors are reported via
stderr and a built-in Hyprland notification even without `-n`. Failure to send
a notification does not change the plugin operation's exit status. Hyprland's
own plugin permission decisions are respected.

## Network and storage

Git uses its normal configuration, credentials, and proxy environment. For
example, with a local SOCKS5 proxy:

```sh
https_proxy=socks5h://127.0.0.1:1081 hyprpm-ng update
```

Interactive child processes receive foreground terminal control for Git
credentials and SSH passphrases. The terminal and its settings are restored
when the child exits or is interrupted.

The tool shallow-fetches the selected commits and their submodules. A remote
that refuses a requested commit produces a visible Git error; the tool does
not silently download the full history. Plugins whose build scripts require
history beyond the selected shallow checkout are outside the initial scope.

- Configuration: `$XDG_CONFIG_HOME/hyprpm-ng/config.toml`.
- Git caches, build worktrees, and artifact indexes:
  `$XDG_CACHE_HOME/hyprpm-ng`.
- Immutable artifacts, the published snapshot, and operation lock:
  `$XDG_DATA_HOME/hyprpm-ng`.
- Per-instance loading records: `$XDG_RUNTIME_DIR/hyprpm-ng`.
- Private, stable IPC aliases: `/tmp/hyprpm-ng-ipc-*`. These symlinks allow
  artifact paths containing spaces to pass through Hyprland's space-delimited
  plugin protocol. The same alias is used for loading and unloading.

The usual XDG defaults apply to config, cache, and data. No root privileges
are needed. Old artifacts are retained because a running session may still
be using them. There is no automatic artifact garbage collection in v1.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Integration tests use real local Git repositories, including pinned commits
and submodules, an IPC socket peer with Hyprland's command encoding, and isolated
stand-ins for the remaining desktop commands and header toolchain.
They require Git and Python 3 but do not touch a live desktop or use the
network. Tests cover batch publication, cancellation, ownership, ABI checks,
notifications, and failed reload recovery.
Regression tests also cover delayed permissions, header changes during builds,
duplicate plugin names, and real Git credential prompts in a pseudo-terminal.

For an optional live check, first build the example plugins into an isolated
state root, then run the nested-session test from a working Wayland session:

```sh
cargo build
validation_root="$(mktemp -d)"
mkdir -p "$validation_root/config/hyprpm-ng"
cp examples/config.toml "$validation_root/config/hyprpm-ng/config.toml"
XDG_CONFIG_HOME="$validation_root/config" \
XDG_CACHE_HOME="$validation_root/cache" \
XDG_DATA_HOME="$validation_root/data" \
    target/debug/hyprpm-ng update
python3 tests/live_session.py "$validation_root" target/debug/hyprpm-ng --permission-delay 6
```

This opens and closes a temporary nested Hyprland window. It validates the Lua
startup hook, both actual plugins, a plugin configuration setting, repeated
reloads, and notifications. It disables seat access and systemd environment
updates for that test compositor. Test logs remain in the validation root.
The optional permission delay enables permission checking and substitutes an
approval dialog only inside the test compositor, exercising replies beyond
hyprctl's normal timeout.
