# rserial

A small, fast serial-port CLI written in Rust for talking to a development
board's TTY directly from your native terminal. Built with
[clap](https://crates.io/crates/clap),
[serialport](https://crates.io/crates/serialport), and
[crossterm](https://crates.io/crates/crossterm).

## Features

- List available serial ports, with optional USB details (VID/PID, manufacturer, serial number).
- Open a port for an interactive, raw-mode terminal session.
- Interactive `connect` mode: pick a port and baud rate from a menu, then stay
  connected with automatic reconnect when the device drops out.
- Noise filtering on macOS: hides Bluetooth, debug-console, and duplicate
  `tty.*` call-in devices so you only see real USB serial adapters.
- QEMU-style escape key: press **Ctrl-A** then **X** to quit a session.

## Installation

Build from source (requires a recent Rust toolchain):

```sh
git clone <repo-url>
cd rserial
cargo build --release
# binary at target/release/rserial
```

Or run directly during development:

```sh
cargo run -- <command>
```

## Usage

```text
rserial <COMMAND>

Commands:
  list     List the available serial ports on the system
  open     Open a serial port and start an interactive terminal session
  connect  Interactively pick a port and baud rate, then connect with auto-reconnect
  help     Print this message or the help of the given subcommand(s)
```

### List ports

```sh
rserial list           # short listing
rserial list --verbose # include USB VID/PID, manufacturer, serial number
```

### Open a port directly

```sh
rserial open /dev/cu.usbserial-140 --baud 115200
```

Options:

| Flag             | Default | Description                          |
| ---------------- | ------- | ------------------------------------ |
| `--baud`, `-b`   | 115200  | Baud rate                            |
| `--data-bits`    | 8       | Data bits (5, 6, 7, 8)               |
| `--stop-bits`    | 1       | Stop bits (1 or 2)                   |
| `--parity`       | none    | Parity (none, odd, even)             |
| `--flow-control` | none    | Flow control (none, software, hardware) |

### Interactive connect with auto-reconnect

```sh
rserial connect            # uses 115200 as the default baud
rserial connect --baud 9600
```

You'll be prompted to select a port and confirm the baud rate (press Enter to
accept the default). If the device disconnects, press any key to reconnect; if
opening the port fails, press any key to retry.

## Session controls

- **Ctrl-A** then **X** — quit the session.
- **Ctrl-A** twice — send a literal Ctrl-A to the device.
- Any other key after **Ctrl-A** — the prefix and the key are both sent through.

## License

MIT
