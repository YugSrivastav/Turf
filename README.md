# Turf

![Turf Launcher](./docs/assets/turf-launcher.jpg)

Turf turns your terminal into a shared workspace where developers and AI coding agents work on the same project together. Right now, Turf supports **Antigravity (`agy`)** as its integrated AI CLI (with more CLIs coming later).

Looking for technical internals? Check [docs/ARCHITECTURE.md](./docs/ARCHITECTURE.md), [docs/ADR.md](./docs/ADR.md), [ROADMAP.md](./ROADMAP.md), and [AGENTS.md](./AGENTS.md).

## How It Works

![Turf Multiplayer Workflow](./docs/assets/workflow.svg)

Both people need to be on the **same Wi-Fi, LAN, or hotspot** (direct local connection—Bluetooth and cloud relay are not supported yet).

1. Run `turf` in your terminal to open the launcher menu.
2. Choose **Create a Turf (`1`)** to host a project. Your system file explorer opens automatically—select the folder and click OK.
3. Share the **room code** (shown in the top-right corner, e.g. `TURF-XXXX`) and your **LAN IP** (shown in the sidebar) with your collaborator.
4. Your collaborator runs `turf`, chooses **Join a Turf (`2`)**, and enters the room code and host IP to connect to your session.
5. On entering Turf, pick **Antigravity (`agy`)** to start working. If `agy` is not installed yet, Turf offers to install it right inside the pane so you do not have to leave.
6. Use the sidebar and commands (`/task`, `/lock`) to coordinate what each person is editing without overwriting each other.

## Getting Started

Install both binaries once with Cargo:

```bash
cargo install --path crates/turf-net
cargo install --path crates/turf-daemon
```

Then start Turf from any terminal:

```bash
turf
```

Useful direct commands:

```bash
turf host .                     # Host the current folder directly
turf join TURF-XXXX 192.168.1.5 # Join a host on your local network
turf attach                     # Re-attach to a detached background session
turf list                       # List active background sessions
```

### Controls

| Input | Action |
| :--- | :--- |
| `Alt+A` | Open Agent CLI picker (`Antigravity agy`) |
| `Alt+T` / Click `+` | Open a new tab |
| Click active tab / Right-click tab | Open tab menu (`New tab`, `Rename`, `Close`) |
| `Alt+1`..`9` / `Alt+W` | Switch tabs / Close active tab |
| `Alt+V` / `Alt+H` *(or `Alt+S`)* | Split vertically / horizontally |
| `F3` / `Alt+O` / `Alt+X` | Cycle panes / Close active pane |
| `Alt+B` | Toggle sidebar |
| `F2` / `Alt+P` *(or `Alt+Enter`)* | Open command modal (`/agent`, `/task`, `/lock`, `/split-h`, `/tab`) |
| `Alt+Up` / `Alt+Down` / Wheel | Scroll history (`Esc` snaps back) |
| Drag / `Ctrl+Shift+C` | Copy text inside active pane |
| Click URL | Open link in browser |
| `F1` / `Alt+?` | Show shortcuts overlay |
| `F4` / `Alt+D` / `Ctrl+Q` | Detach session / Quit Turf |

## Contributing & License

`main` is protected—open a Pull Request for changes. Read [CONTRIBUTING.md](./CONTRIBUTING.md), [CODE_OF_CONDUCT.md](./CODE_OF_CONDUCT.md), and [SECURITY.md](./SECURITY.md). Licensed under [MIT](./LICENSE).
