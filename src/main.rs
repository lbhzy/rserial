use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{
    Parser, Subcommand,
    builder::styling::{AnsiColor, Effects, Styles},
};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use serialport::{DataBits, FlowControl, Parity, SerialPortInfo, SerialPortType, StopBits};

const CLAP_STYLES: Styles = Styles::styled()
    .header(AnsiColor::Yellow.on_default().effects(Effects::BOLD))
    .usage(AnsiColor::Yellow.on_default().effects(Effects::BOLD))
    .literal(AnsiColor::Green.on_default().effects(Effects::BOLD))
    .placeholder(AnsiColor::Cyan.on_default())
    .valid(AnsiColor::Green.on_default())
    .invalid(AnsiColor::Red.on_default().effects(Effects::BOLD))
    .error(AnsiColor::Red.on_default().effects(Effects::BOLD));

/// A simple serial-port CLI for talking to a development board's TTY in a
/// native terminal.
#[derive(Parser)]
#[command(name = "rserial", version, about, long_about = None)]
#[command(styles = CLAP_STYLES)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List the available serial ports on the system.
    List {
        /// Show detailed port information (USB VID/PID, manufacturer, etc.).
        #[arg(short, long)]
        verbose: bool,
    },
    /// Open a serial port and start an interactive terminal session.
    Open {
        /// Serial device path, e.g. /dev/ttyUSB0 or /dev/tty.usbserial-xxxx.
        port: String,

        /// Baud rate.
        #[arg(short, long, default_value_t = 115200)]
        baud: u32,

        /// Data bits (5, 6, 7, 8).
        #[arg(long, default_value_t = 8)]
        data_bits: u8,

        /// Stop bits (1 or 2).
        #[arg(long, default_value_t = 1)]
        stop_bits: u8,

        /// Parity (none, odd, even).
        #[arg(long, default_value = "none")]
        parity: String,

        /// Flow control (none, software, hardware).
        #[arg(long, default_value = "none")]
        flow_control: String,
    },
    /// Interactively pick a port and baud rate, then connect with auto-reconnect.
    Connect {
        /// Default baud rate offered in the prompt.
        #[arg(short, long, default_value_t = 115200)]
        baud: u32,
    },
}

/// How an interactive session ended.
enum SessionExit {
    /// The user requested to quit (Ctrl-A then X).
    Quit,
    /// The device went away (port read/write failed).
    Disconnected,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::List { verbose } => list_ports(verbose),
        Command::Open {
            port,
            baud,
            data_bits,
            stop_bits,
            parity,
            flow_control,
        } => open_port(&port, baud, data_bits, stop_bits, &parity, &flow_control),
        Command::Connect { baud } => connect_interactive(baud),
    }
}

/// Filter out virtual / system serial ports that macOS reports but that are
/// useless for connecting to a development board (Bluetooth, debug console,
/// and the duplicate tty.* call-in devices).
fn is_usable(p: &SerialPortInfo) -> bool {
    let name = p.port_name.to_lowercase();
    if name.contains("bluetooth") || name.contains("debug-console") {
        return false;
    }
    // On macOS every device shows up twice as cu.* (call-out) and tty.*
    // (call-in). Keep only the cu.* variant, which is what you use to connect.
    // macOS also exposes Bluetooth/PCI virtual TTYs (audio devices, the debug
    // console, etc.) that are useless for a dev board, so keep USB/unknown only.
    #[cfg(target_os = "macos")]
    {
        if p.port_name.starts_with("/dev/tty.") {
            return false;
        }
        if matches!(
            p.port_type,
            SerialPortType::BluetoothPort | SerialPortType::PciPort
        ) {
            return false;
        }
    }
    true
}

/// Enumerate ports and drop the ones `is_usable` rejects.
fn usable_ports() -> Result<Vec<SerialPortInfo>> {
    let ports = serialport::available_ports().context("failed to enumerate serial ports")?;
    Ok(ports.into_iter().filter(is_usable).collect())
}

fn list_ports(verbose: bool) -> Result<()> {
    let ports = usable_ports()?;
    if ports.is_empty() {
        println!("No usable serial ports found.");
        return Ok(());
    }

    for p in ports {
        match &p.port_type {
            SerialPortType::UsbPort(info) if verbose => {
                println!("{}", p.port_name);
                println!("  type: USB");
                println!("  VID:PID: {:04x}:{:04x}", info.vid, info.pid);
                if let Some(m) = &info.manufacturer {
                    println!("  manufacturer: {m}");
                }
                if let Some(prod) = &info.product {
                    println!("  product: {prod}");
                }
                if let Some(sn) = &info.serial_number {
                    println!("  serial number: {sn}");
                }
            }
            SerialPortType::UsbPort(info) => {
                let product = info.product.as_deref().unwrap_or("USB Serial");
                println!("{} ({product})", p.port_name);
            }
            SerialPortType::BluetoothPort => println!("{} (Bluetooth)", p.port_name),
            SerialPortType::PciPort => println!("{} (PCI)", p.port_name),
            SerialPortType::Unknown => println!("{} (Unknown)", p.port_name),
        }
    }
    Ok(())
}

fn parse_data_bits(bits: u8) -> Result<DataBits> {
    Ok(match bits {
        5 => DataBits::Five,
        6 => DataBits::Six,
        7 => DataBits::Seven,
        8 => DataBits::Eight,
        other => anyhow::bail!("unsupported data bits: {other}"),
    })
}

fn parse_stop_bits(bits: u8) -> Result<StopBits> {
    Ok(match bits {
        1 => StopBits::One,
        2 => StopBits::Two,
        other => anyhow::bail!("unsupported stop bits: {other}"),
    })
}

fn parse_parity(p: &str) -> Result<Parity> {
    Ok(match p.to_lowercase().as_str() {
        "none" | "n" => Parity::None,
        "odd" | "o" => Parity::Odd,
        "even" | "e" => Parity::Even,
        other => anyhow::bail!("unsupported parity: {other}"),
    })
}

fn parse_flow_control(f: &str) -> Result<FlowControl> {
    Ok(match f.to_lowercase().as_str() {
        "none" | "n" => FlowControl::None,
        "software" | "sw" => FlowControl::Software,
        "hardware" | "hw" => FlowControl::Hardware,
        other => anyhow::bail!("unsupported flow control: {other}"),
    })
}

/// Build and open a serial port handle with 8N1-style settings.
fn open_serial(
    port: &str,
    baud: u32,
    data_bits: u8,
    stop_bits: u8,
    parity: &str,
    flow_control: &str,
) -> Result<Box<dyn serialport::SerialPort>> {
    serialport::new(port, baud)
        .data_bits(parse_data_bits(data_bits)?)
        .stop_bits(parse_stop_bits(stop_bits)?)
        .parity(parse_parity(parity)?)
        .flow_control(parse_flow_control(flow_control)?)
        .timeout(Duration::from_millis(50))
        .open()
        .with_context(|| format!("failed to open serial port {port}"))
}

fn open_port(
    port: &str,
    baud: u32,
    data_bits: u8,
    stop_bits: u8,
    parity: &str,
    flow_control: &str,
) -> Result<()> {
    let serial = open_serial(port, baud, data_bits, stop_bits, parity, flow_control)?;

    eprintln!("Connected to {port} @ {baud}. Press Ctrl-A then X to quit.");

    run_connection(serial, false)?;
    eprintln!("\r\nConnection closed.");
    Ok(())
}

/// Interactively select a port and baud rate, then connect with reconnect.
fn connect_interactive(default_baud: u32) -> Result<()> {
    let ports = usable_ports()?;
    if ports.is_empty() {
        println!("No usable serial ports found.");
        return Ok(());
    }

    println!("Available serial ports:");
    for (i, p) in ports.iter().enumerate() {
        let label = match &p.port_type {
            SerialPortType::UsbPort(info) => info.product.as_deref().unwrap_or("USB Serial"),
            SerialPortType::BluetoothPort => "Bluetooth",
            SerialPortType::PciPort => "PCI",
            SerialPortType::Unknown => "Unknown",
        };
        println!("  [{}] {} ({label})", i + 1, p.port_name);
    }

    let port = loop {
        let line = prompt(&format!("Select a port [1-{}]: ", ports.len()))?;
        match line.trim().parse::<usize>() {
            Ok(n) if n >= 1 && n <= ports.len() => break ports[n - 1].port_name.clone(),
            _ => eprintln!("Invalid selection, try again."),
        }
    };

    let baud = loop {
        let line = prompt(&format!("Baud rate [{default_baud}]: "))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break default_baud;
        }
        match trimmed.parse::<u32>() {
            Ok(b) if b > 0 => break b,
            _ => eprintln!("Invalid baud rate, try again."),
        }
    };

    // Reconnect loop: a disconnect never exits the process.
    loop {
        match open_serial(&port, baud, 8, 1, "none", "none") {
            Ok(serial) => {
                eprintln!("Connected to {port} @ {baud}. Press Ctrl-A then X to quit.");
                match run_connection(serial, true)? {
                    SessionExit::Quit => {
                        eprintln!("\r\nConnection closed.");
                        return Ok(());
                    }
                    SessionExit::Disconnected => {
                        eprintln!("\r\nReconnecting to {port}...");
                    }
                }
            }
            Err(e) => {
                eprintln!("\nCould not open {port}: {e}.");
                eprintln!("Press any key to retry, or Ctrl-C to quit...");
                wait_for_key()?;
            }
        }
    }
}

/// Print a prompt (no newline) and read a line from stdin.
fn prompt(msg: &str) -> Result<String> {
    let mut stdout = std::io::stdout();
    stdout.write_all(msg.as_bytes())?;
    stdout.flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line)
}

/// Block until the user presses a single key. Uses raw mode so a bare keypress
/// (no Enter) is enough.
fn wait_for_key() -> Result<()> {
    enable_raw_mode().context("failed to enter terminal raw mode")?;
    let mut byte = [0u8; 1];
    let result = std::io::stdin().read_exact(&mut byte);
    let _ = disable_raw_mode();
    result.context("failed to read key")?;
    Ok(())
}

/// Enter raw mode, run the session, and always restore the terminal.
fn run_connection(serial: Box<dyn serialport::SerialPort>, reconnectable: bool) -> Result<SessionExit> {
    enable_raw_mode().context("failed to enter terminal raw mode")?;
    let result = run_session(serial, reconnectable);
    let _ = disable_raw_mode();
    result
}

/// A reader thread copies serial -> stdout; the main thread copies stdin ->
/// serial. The escape sequence Ctrl-A then X quits the session.
fn run_session(
    mut serial: Box<dyn serialport::SerialPort>,
    reconnectable: bool,
) -> Result<SessionExit> {
    const PREFIX: u8 = 0x01; // Ctrl-A
    const QUIT: u8 = b'x';

    let running = Arc::new(AtomicBool::new(true));
    let disconnected = Arc::new(AtomicBool::new(false));

    // Reader thread: serial -> stdout.
    let mut reader = serial.try_clone().context("failed to clone serial handle")?;
    let running_reader = Arc::clone(&running);
    let disconnected_reader = Arc::clone(&disconnected);
    let reader_handle = thread::spawn(move || {
        let mut buf = [0u8; 1024];
        let mut stdout = std::io::stdout();
        while running_reader.load(Ordering::Relaxed) {
            match reader.read(&mut buf) {
                Ok(0) => {}
                Ok(n) => {
                    if stdout.write_all(&buf[..n]).is_err() {
                        break;
                    }
                    let _ = stdout.flush();
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(_) => {
                    // The device went away.
                    disconnected_reader.store(true, Ordering::Relaxed);
                    running_reader.store(false, Ordering::Relaxed);
                    let hint = if reconnectable {
                        "Press any key to reconnect."
                    } else {
                        "Press any key to exit."
                    };
                    eprint!("\r\n[Device disconnected] {hint}\r\n");
                    let _ = std::io::stderr().flush();
                    break;
                }
            }
        }
    });

    // Main thread: stdin -> serial, with Ctrl-A X to quit.
    //
    // We forward the raw bytes the terminal emulator produces, reading in
    // chunks so that multi-byte escape sequences (e.g. an arrow key sends
    // ESC [ A or ESC O A) stay together and are written to the serial port in a
    // single, gap-free write. Splitting such a sequence across separate
    // writes/flushes makes the remote pager (`less`, used by `apt search`)
    // treat the lone ESC as a cancel key, which is why the arrow keys appeared
    // to stop working.
    let mut stdin = std::io::stdin();
    let mut buf = [0u8; 1024];
    let mut pending_prefix = false;
    let mut exit = SessionExit::Disconnected;

    while running.load(Ordering::Relaxed) {
        match stdin.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                // A key pressed after a disconnect just acknowledges the prompt.
                if disconnected.load(Ordering::Relaxed) {
                    break;
                }

                let mut out = Vec::with_capacity(n);
                let mut quit = false;

                for &b in &buf[..n] {
                    if pending_prefix {
                        pending_prefix = false;
                        match b {
                            QUIT | b'X' => {
                                exit = SessionExit::Quit;
                                quit = true;
                                break;
                            }
                            // Ctrl-A twice sends a literal Ctrl-A.
                            PREFIX => out.push(PREFIX),
                            // Any other key: pass the prefix through, then the key.
                            other => {
                                out.push(PREFIX);
                                out.push(other);
                            }
                        }
                    } else if b == PREFIX {
                        pending_prefix = true;
                    } else {
                        out.push(b);
                    }
                }

                if !out.is_empty() {
                    if serial.write_all(&out).is_err() {
                        break;
                    }
                    let _ = serial.flush();
                }

                if quit {
                    break;
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => continue,
            Err(_) => break,
        }
    }

    running.store(false, Ordering::Relaxed);
    let _ = reader_handle.join();

    if disconnected.load(Ordering::Relaxed) {
        Ok(SessionExit::Disconnected)
    } else {
        Ok(exit)
    }
}
