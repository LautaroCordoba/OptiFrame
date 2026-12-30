# OptiFrame · Optimizer for Fortnite

Session-based optimizer for Windows 10/11, aimed at Fortnite on modest hardware.

> Independent project, not affiliated with Epic Games or NVIDIA.

[Documentación completa en español](README.md)

## License

Proprietary software, not open source: all rights reserved. See [LICENSE](LICENSE).

## What it does

- Applies reversible tweaks only while the program is open; everything is restored on exit.
- The window lists every change it applies; the console shows a preview and asks first.
- Measures the FPS of every game session automatically (own passive ETW meter), splits
  lobby from match and keeps a history; compares sessions with and without the
  optimizations and reports honestly, including "no significant difference".
- Programs you tick under **Settings > Close when playing** are closed (none by default,
  and they are not reopened).
- "Open Fortnite" closes Fortnite and the Epic launcher if they are open, applies the
  tweaks and reopens the game.

## What it does NOT do

- No code injection, no game memory access, no handles to the game process.
- No interference with EasyAntiCheat, no network connections, no telemetry.

## Build

```bash
cargo build --release
```

## Try without changing anything

```bash
optiframe-cli.exe --dry-run
```

## Recover

```bash
optiframe.exe --recover
```

## Risks

The CPU priority tweak uses the IFEO `PerfOptions` registry key. Epic has no official
position on it. Use at your own risk.

_Sections to translate: requirements, usage, evidence table._
