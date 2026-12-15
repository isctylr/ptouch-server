# ptouch-server

A cross-platform Rust label server for USB Brother P-touch label printers (tested on **Brother PT-2430PC** on macOS, and built for macOS, Linux, and Windows) that combines:

- **Rust (`axum` + `rmcp`) backend** owning USB access through a single serialized lock, serving upstream Labeler with dynamic addon injection
- **[`isctylr/labeler`](https://github.com/isctylr/labeler)** (fork of [`PhilippMundhenk/labeler`](https://github.com/PhilippMundhenk/labeler), MIT) as an unmodified git submodule (`vendor/labeler`) for the Web UI
- **[`isctylr/ptouch-rs`](https://github.com/isctylr/ptouch-rs)** (fork of [`vowstar/ptouch-rs`](https://github.com/vowstar/ptouch-rs), GPL-3.0-or-later) as a git submodule (`vendor/ptouch-rs`), with its `ptouch` CLI invoked as an external subprocess
- **Remembered Tape Cassette Profiles** merging live hardware-detected tape width (`PT-2430PC` detects width mechanically) with persisted background/foreground colors and TZe presets
- **Preview Zoom & Millimeter Side Ruler** (`−`, `100%`, `+`, `Fit`) layered onto Labeler's preview bar via `addon/`
- **Streamable HTTP MCP Server (`/mcp`)** allowing AI agents to lay out labels, return realistic tape-colored PNG previews for approval, and print upon confirmation

---

## PT-2430PC Hardware Setup

1. Connect the Brother **PT-2430PC** via USB and power it on (use the AC adapter to avoid the 20-minute battery auto power-off).
2. **Important:** Set the physical mode slide switch on the back to **`E`** (standard PC/driver mode, not `EL` / Editor Lite).
   - In `EL` mode, the printer mounts as a USB mass-storage device and blocks raw printing.
   - Switched to `E`, it enumerates as `04f9:202d` and works directly with `ptouch`.
3. **Tape detection behavior:**
   - The PT-2430PC automatically detects **tape width** (`3.5`, `6`, `9`, `12`, `18`, `24` mm) and **media type** (`Laminated tape`) via mechanical sensors.
   - It does **not** sense tape background or text colors (`Unknown tape color` / `Unknown text color`). Use the **Tape Cassette…** button in the Web UI (or the `set_loaded_tape` MCP tool) to set your loaded cassette's colors and SKU—`ptouch-server` remembers it across restarts and warns you if the hardware-detected width changes.

---

## Cloning & Submodules

This repository uses unmodified git submodules so upstream updates can be pulled cleanly without merge conflicts:

```bash
git clone --recurse-submodules https://github.com/isctylr/ptouch-server.git
cd ptouch-server

# Or if already cloned without submodules:
git submodule update --init --recursive
```

To pull updates into the forked submodules later:

```bash
git submodule update --remote --merge
```

If you prefer building `ptouch` directly from the included submodule instead of downloading a release binary:

```bash
# On macOS (requires libusb via Homebrew)
brew install libusb
cargo build --release --manifest-path vendor/ptouch-rs/Cargo.toml --bin ptouch
```

---

## Prerequisites

- **Rust toolchain** (e.g. `brew install rust` on macOS, or `rustup`)
- **`ptouch` CLI (`vowstar/ptouch-rs`)**: available on `PATH` (e.g. `/opt/homebrew/bin/ptouch`) or pass `--ptouch-bin` / `PTOUCH_BIN`

Verify the printer is visible:

```bash
ptouch doctor --probe --json
ptouch info
```

---

## Running Locally

```bash
# Run against the live USB printer (default bind: [::]:8631)
cargo run --release

# Or run in mock mode (no printer required; simulates a 12mm PT-2430PC)
cargo run -- --mock
```

Open the Web UI at `http://127.0.0.1:8631/` (or `http://<your-host>.local:8631/` on your LAN).

---

## Configuration

All options can be passed as CLI flags or environment variables:

| Flag | Env Var | Default | Description |
| --- | --- | --- | --- |
| `--bind` | `PTOUCH_BIND` | `[::]:8631` | Listen address and port (dual-stack IPv4 + IPv6) |
| `--public-url` | `PTOUCH_PUBLIC_URL` | `http://127.0.0.1:<port>` | Base URL shown in MCP approval links (set to e.g. `http://label-server.local:8631` for LAN links) |
| `--token` | `PTOUCH_API_TOKEN` | unset | Optional Bearer token required on `/mcp` and API routes |
| `--ptouch-bin` | `PTOUCH_BIN` | `ptouch` | Path to `vowstar/ptouch-rs` `ptouch` binary |
| `--data-dir` | `PTOUCH_DATA_DIR` | OS-specific (`~/Library/Application Support/ptouch-server` on macOS, `$XDG_DATA_HOME/ptouch-server` or `~/.local/share/ptouch-server` on Linux, `%APPDATA%\ptouch-server` on Windows) | Persisted `state.json`, staged job previews, and print logs |
| `--web-dir` | `PTOUCH_WEB_DIR` | `./vendor/labeler/public` (falls back to `./web`) | Labeler static assets directory |
| `--addon-dir` | `PTOUCH_ADDON_DIR` | `./addon` (falls back to `./web`) | `ptouch-server` Web UI addon directory (`ptouch-server-addon.{js,css}`) |
| `--fonts-dir` | `PTOUCH_FONTS_DIR` | `./vendor/labeler/fonts` (falls back to `./fonts`) | Custom `.ttf`/`.otf`/`.woff`/`.woff2` fonts served to Labeler |
| `--mock` | `PTOUCH_MOCK` | `false` | Simulate PT-2430PC without sending USB print commands |

---

## Deploying as a Background Service

### macOS (`launchd`)

Docker Desktop on macOS cannot pass USB devices into containers, so macOS deployment scripts live in `deploy/macos/`:

```bash
# Optional: protect API & MCP with a Bearer token and set LAN URL
export PTOUCH_API_TOKEN="your-secret-token"
export PTOUCH_PUBLIC_URL="http://$(scutil --get LocalHostName).local:8631"

./deploy/macos/install-launchd.sh
```

To stop and uninstall:

```bash
./deploy/macos/uninstall-launchd.sh
```

Logs are written to `~/Library/Logs/ptouch-server/`.

---

## MCP Integration (`Streamable HTTP`)

Point Antigravity (or any Streamable HTTP MCP client) to:

- Local: `http://127.0.0.1:8631/mcp`
- LAN / Tailscale: `http://<your-host>.local:8631/mcp`

Example MCP client config:

```json
{
  "mcpServers": {
    "ptouch-server": {
      "url": "http://127.0.0.1:8631/mcp",
      "headers": {
        "Authorization": "Bearer your-secret-token"
      }
    }
  }
}
```

### Available MCP Tools

- `get_printer_status` — live hardware status merged with remembered tape colors and mismatch warning
- `list_tape_presets` — saved TZe cassette presets
- `set_loaded_tape` — update remembered tape width, background/foreground colors, and SKU
- `preview_label` — renders a label offline (text, optional QR code, or PNG), stages a `job_id`, and returns a realistic tape-colored preview PNG (`image/png`) without printing
- `print_label` — prints a previously previewed `job_id` (refuses and links to the Web UI if **"Require Web UI click to approve agent prints"** is enabled)
- `list_pending_jobs` / `cancel_job` — inspect or cancel staged jobs

### Security Notes

- Mutating API requests and `/mcp` validate the `Origin` header against `Host` when an `Origin` is present (blocking cross-site browser requests / DNS rebinding while permitting non-browser MCP clients).
- For access outside your trusted LAN, set `PTOUCH_API_TOKEN` and connect over **Tailscale** rather than exposing plain HTTP directly to the public internet.

---

## Attribution & Licenses

- `ptouch-server` backend, addon UI (`addon/`), and deployment scripts are licensed under the **MIT License** (see [LICENSE](LICENSE)).
- Web UI in `vendor/labeler/` is an unmodified submodule of [`isctylr/labeler`](https://github.com/isctylr/labeler) (forked from [`PhilippMundhenk/labeler`](https://github.com/PhilippMundhenk/labeler), **MIT License** — see `vendor/labeler/LICENSE`).
- Hardware communication uses the `ptouch` CLI from [`isctylr/ptouch-rs`](https://github.com/isctylr/ptouch-rs) (forked from [`vowstar/ptouch-rs`](https://github.com/vowstar/ptouch-rs), **GPL-3.0-or-later**) invoked as an external subprocess.
