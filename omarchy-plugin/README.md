# hyprgroup bar widget

An [omarchy-shell](https://github.com/basecamp/omarchy) (Quickshell) bar widget that shows the
Hyprland virtual-desktop group you are currently in. Click it for a switcher panel: pick a group
to switch to it — instantly, on every monitor (pure focus, nothing is relaunched). Right-click for
the dmenu picker. Bring groups up or down, capture, delete and edit with the `hyprgroup` CLI.

It reads `$XDG_RUNTIME_DIR/hyprgroup/state.json`, which `hyprgroup watch` (the
`hyprgroup-watch` user service) republishes on every desktop change — so the bar never polls.

## Install (omarchy-shell)

From a packaged install:

```sh
/usr/share/hyprgroup/omarchy-plugin/install.sh
```

From a source checkout:

```sh
omarchy-plugin/install.sh
```

This links the plugin into `~/.config/omarchy/plugins/hyprgroup`, enables it, and starts the
`hyprgroup-watch` service. A new QML widget renders at the next shell start (log out/in, or
restart omarchy-shell).

## Other bars (Waybar, etc.)

`hyprgroup watch --stdout` prints one JSON status object per line on every change — a drop-in
source for a Waybar `custom` module or any other bar:

```jsonc
// ~/.config/waybar/config
"custom/hyprgroup": {
  "exec": "hyprgroup watch --stdout",
  "return-type": "json",
  "format": "{}",
  "on-click": "hyprgroup"
}
```

Each line is the full status object; map `focused_groups[0]` to the bar text in a small wrapper
if you want just the focused group's name.
