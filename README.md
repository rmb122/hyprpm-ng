# hyprpm-ng

**hyprpm, for humans.**

A Hyprland plugin manager with a simple routine: choose your plugins in a TOML
file, build them, and load them when you're ready.

## Why hyprpm-ng?

- **No Hyprland clone.** Reuses the matching development headers already
  installed on your system.
- **No sudo for plugin management.** Downloads, builds, and plugin installation
  run as your normal user.
- **No `/var/cache` clutter.** Plugin sources and builds live in your own
  directories, following XDG conventions.

Plugin repositories use shallow fetches, unchanged builds are reused, and
download and build output is shown as it happens.

## Install

You'll need:

- Hyprland with matching development headers available through `pkg-config`.
- Git, `pkg-config`, and a C++23 compiler.
- The build tools your plugins require. The examples below use CMake and Make.

To install hyprpm-ng from this repository, you'll also need Rust and Cargo:

```sh
cargo install --path . --locked
```

Make sure Cargo's bin directory is in the `PATH` used by both your terminal
and Hyprland.

## Choose your plugins

Create `~/.config/hyprpm-ng/config.toml`:

```toml
[repositories.hy3]
url = "https://github.com/outfoxxed/hy3"
plugins = ["hy3"]

[repositories.official]
url = "https://github.com/hyprwm/hyprland-plugins"
plugins = ["hyprbars"]
```

Only the plugins you list are built and loaded. To add or remove a plugin,
edit this file, then run `update` followed by `reload`.

You can add `rev = "<branch, tag, or commit>"` to a repository to choose a
specific revision. Otherwise, hyprpm-ng uses the repository's version pins for
your Hyprland release when available, or its default branch.

Choose repositories you trust: their build commands run as your user.

## Update and load

```sh
hyprpm-ng update
hyprpm-ng status
hyprpm-ng reload -n
```

- `update` fetches and builds your configured plugins.
- `status` checks your setup and shows what's built and loaded.
- `reload` applies the latest successful build to your current session.
  `-n` adds a success notification; errors are reported even without it.

Your current plugins keep running while an update builds. If any build fails,
the last successful set stays available. Running `reload` again when that set
is already loaded leaves it in place.

After upgrading Hyprland, restart it before loading plugins built for the new
version. If Hyprland asks for permission to load a plugin, complete the prompt.
If you interrupted the load, finish the prompt and run `reload` again.

Avoid loading the same plugin through multiple tools. A configured plugin
already loaded elsewhere will be reported as a conflict.

## Load at login

Add this to your Hyprland Lua configuration. If you already have a
`hyprland.start` handler, add the `hl.exec_cmd` line to it:

```lua
hl.on("hyprland.start", function()
    hl.exec_cmd("hyprpm-ng reload -n")
end)
```

Login loads the plugins you've already built. Downloads and compilation happen
when you run `update`.

## Use a proxy

Your normal Git configuration and proxy environment apply. For example:

```sh
https_proxy=socks5h://127.0.0.1:1081 hyprpm-ng update
```

Replace the address and port with those of your proxy.

## Your files

| What | Default location |
| --- | --- |
| Plugin configuration | `~/.config/hyprpm-ng/config.toml` |
| Downloaded sources and build cache | `~/.cache/hyprpm-ng/` |
| Compiled plugins and saved build state | `~/.local/share/hyprpm-ng/` |

`XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, and `XDG_DATA_HOME` are respected when set.
Hyprland headers are read from your system installation.
