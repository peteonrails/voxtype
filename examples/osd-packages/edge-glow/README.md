# Edge Glow

`edge-glow` is a Quickshell OSD style package for Voxtype that pairs an
active-window bottom-weighted fluid border glow with a compact bottom-center
recording pill.

Colors follow the active Omarchy theme live (`accent`, `recording`,
`transcribing`, `background`, and `foreground`), falling back to Voxtype's
built-in semantic palette on other desktops. On Hyprland, the glow tracks the
focused window's bounds and `decoration:rounding`; on other compositors, the
compact recording pill renders cleanly on its own.

## Enable

```bash
voxtype config set osd.style edge-glow
systemctl --user restart voxtype
```

## Run from source

```bash
mkdir -p "$XDG_RUNTIME_DIR/voxtype"
printf recording > "$XDG_RUNTIME_DIR/voxtype/state"

cargo run --bin voxtype-osd-quickshell -- \
  --qml-path quickshell \
  --style examples/osd-packages/edge-glow \
  --no-daemonize
```

Hide the OSD:

```bash
printf idle > "$XDG_RUNTIME_DIR/voxtype/state"
```

## Package Shape

- `voxtype-osd.toml`: package metadata, Omarchy palette selection, fallback
  recipe data, and the `qml_entry` declaration.
- `EdgeGlow.qml`: custom QML loaded by the Quickshell OSD host.
