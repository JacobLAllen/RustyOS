//! Display and input broker process.
//!
//! The desktop session runs as uid 1000 without `/dev` access (Landlock
//! removes the device grant). This helper runs as uid 1001 with a fixed
//! Landlock policy limited to `/dev` and `/run/rustyos`, reads evdev input and
//! drives DRM/KMS or fbdev, and exposes both over Unix sockets plus a shared
//! frame file:
//!
//! * `/run/rustyos/display.sock`: session sends frame checksums, broker copies
//!   the RGBA frame from `/run/rustyos/frame.bin` into the framebuffer.
//! * `/run/rustyos/input.sock`: broker forwards serialized `DesktopInput`
//!   events to the session.
//! * `/run/rustyos/broker.ready`: written by the broker after the sockets are
//!   bound; PID 1 uses it before handing the display to the session.
//!
//! The broker is safe Rust except for the calls into `framebuffer`,
//! `rustyos-linux-input`, and `rustyos-sys`.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::thread;
use std::time::Duration;

use framebuffer::Framebuffer;
use glass_render::{checksum_bytes, Canvas};
use rustyos_shell::keys::{DesktopInput, Key, Modifiers, MouseButton};

use crate::input::InputHub;
use crate::test_mode::BrokerFailMode;
use crate::uptime_ms_from_proc;

pub const BROKER_UID: u32 = 1001;
pub const SESSION_UID: u32 = 1000;
pub const RUN_DIR: &str = "/run/rustyos";
pub const FRAME_FILE: &str = "/run/rustyos/frame.bin";
pub const INPUT_SOCK: &str = "/run/rustyos/input.sock";
pub const DISPLAY_SOCK: &str = "/run/rustyos/display.sock";
pub const READY_FILE: &str = "/run/rustyos/broker.ready";

fn log(message: &str) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "[rustyos] {message}");
    let _ = out.flush();
}

fn uptime_ms() -> Option<u64> {
    let text = fs::read_to_string("/proc/uptime").ok()?;
    uptime_ms_from_proc(&text)
}

fn effective_uid() -> Option<u32> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            return rest.split_whitespace().nth(1)?.parse().ok();
        }
    }
    None
}

fn proc_status_field(name: &str) -> Option<String> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some((key, value)) = line.split_once(':') {
            if key == name {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

fn wait_for_framebuffer(prefer_drm: bool) -> Option<Framebuffer> {
    for _ in 0..40 {
        let opened = if prefer_drm {
            Framebuffer::open_default()
        } else {
            Framebuffer::open_path("/dev/fb0")
        };
        if let Ok(fb) = opened {
            return Some(fb);
        }
        thread::sleep(Duration::from_millis(20));
    }
    None
}

fn landlock_probe() -> &'static str {
    match OpenOptions::new().write(true).open("/proc/self/comm") {
        Ok(_) => "allowed",
        Err(error) if matches!(error.raw_os_error(), Some(1 | 13)) => "blocked",
        Err(_) => "error",
    }
}

fn home_probe() -> &'static str {
    let path = "/home/rusty/.rustyos-broker-probe";
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(path);
            "allowed"
        }
        Err(error) if matches!(error.raw_os_error(), Some(1 | 13 | 30)) => "blocked",
        Err(_) => "error",
    }
}

fn seccomp_probe() -> &'static str {
    match rustyos_sys::probe_seccomp_denied() {
        Err(error) if error.raw_os_error() == Some(1) => "blocked",
        Err(_) => "error",
        Ok(()) => "allowed",
    }
}

fn encode_input(input: &DesktopInput) -> Vec<u8> {
    let mut payload = Vec::with_capacity(9);
    match input {
        DesktopInput::PointerAbs { x, y } => {
            payload.push(b'A');
            payload.extend_from_slice(&x.to_le_bytes());
            payload.extend_from_slice(&y.to_le_bytes());
        }
        DesktopInput::PointerRel { dx, dy } => {
            payload.push(b'R');
            payload.extend_from_slice(&dx.to_le_bytes());
            payload.extend_from_slice(&dy.to_le_bytes());
        }
        DesktopInput::PointerButton { button, pressed } => {
            payload.push(b'B');
            payload.push(match button {
                MouseButton::Left => 0,
                MouseButton::Right => 1,
                MouseButton::Middle => 2,
            });
            payload.push(u8::from(*pressed));
        }
        DesktopInput::Wheel { delta } => {
            payload.push(b'W');
            payload.extend_from_slice(&delta.to_le_bytes());
        }
        DesktopInput::Key { key, mods } => {
            payload.push(b'K');
            let (tag, ch) = match key {
                Key::Char(ch) => (0u8, *ch as u32),
                Key::Enter => (1, 0),
                Key::Backspace => (2, 0),
                Key::Delete => (3, 0),
                Key::Tab => (4, 0),
                Key::Escape => (5, 0),
                Key::Up => (6, 0),
                Key::Down => (7, 0),
                Key::Left => (8, 0),
                Key::Right => (9, 0),
                Key::Home => (10, 0),
                Key::End => (11, 0),
            };
            payload.push(tag);
            payload.extend_from_slice(&ch.to_le_bytes());
            payload.push(
                u8::from(mods.shift) | (u8::from(mods.ctrl) << 1) | (u8::from(mods.alt) << 2),
            );
        }
    }
    payload
}

fn decode_input(payload: &[u8]) -> Option<DesktopInput> {
    let f32_at = |offset: usize| -> Option<f32> {
        let bytes: [u8; 4] = payload.get(offset..offset + 4)?.try_into().ok()?;
        Some(f32::from_le_bytes(bytes))
    };
    match *payload.first()? {
        b'A' => Some(DesktopInput::PointerAbs {
            x: f32_at(1)?,
            y: f32_at(5)?,
        }),
        b'R' => Some(DesktopInput::PointerRel {
            dx: f32_at(1)?,
            dy: f32_at(5)?,
        }),
        b'B' => {
            let button = match *payload.get(1)? {
                0 => MouseButton::Left,
                1 => MouseButton::Right,
                2 => MouseButton::Middle,
                _ => return None,
            };
            Some(DesktopInput::PointerButton {
                button,
                pressed: *payload.get(2)? != 0,
            })
        }
        b'W' => {
            let bytes: [u8; 4] = payload.get(1..5)?.try_into().ok()?;
            Some(DesktopInput::Wheel {
                delta: i32::from_le_bytes(bytes),
            })
        }
        b'K' => {
            let tag = *payload.get(1)?;
            let ch: [u8; 4] = payload.get(2..6)?.try_into().ok()?;
            let ch = char::from_u32(u32::from_le_bytes(ch))?;
            let mods = *payload.get(6)?;
            let key = match tag {
                0 => Key::Char(ch),
                1 => Key::Enter,
                2 => Key::Backspace,
                3 => Key::Delete,
                4 => Key::Tab,
                5 => Key::Escape,
                6 => Key::Up,
                7 => Key::Down,
                8 => Key::Left,
                9 => Key::Right,
                10 => Key::Home,
                11 => Key::End,
                _ => return None,
            };
            Some(DesktopInput::Key {
                key,
                mods: Modifiers {
                    shift: mods & 1 != 0,
                    ctrl: mods & 2 != 0,
                    alt: mods & 4 != 0,
                },
            })
        }
        _ => None,
    }
}

/// Session-side input client. Owns the receiver fed by a reader thread that
/// decodes length-prefixed events from `/run/rustyos/input.sock`.
pub struct InputClient {
    rx: Receiver<DesktopInput>,
    devices: usize,
}

impl InputClient {
    fn start(stream: UnixStream, devices: usize) -> Result<Self, String> {
        stream
            .set_read_timeout(None)
            .map_err(|error| format!("input socket timeout: {error}"))?;
        let (tx, rx) = mpsc::channel::<DesktopInput>();
        thread::Builder::new()
            .name("input-client".to_string())
            .spawn(move || {
                let mut reader = BufReader::new(stream);
                loop {
                    let mut len_bytes = [0u8; 2];
                    if reader.read_exact(&mut len_bytes).is_err() {
                        break;
                    }
                    let len = usize::from(u16::from_le_bytes(len_bytes));
                    if len == 0 || len > 64 {
                        break;
                    }
                    let mut payload = vec![0u8; len];
                    if reader.read_exact(&mut payload).is_err() {
                        break;
                    }
                    let Some(input) = decode_input(&payload) else {
                        continue;
                    };
                    if tx.send(input).is_err() {
                        break;
                    }
                }
            })
            .map_err(|error| format!("input client thread: {error}"))?;
        Ok(Self { rx, devices })
    }

    pub fn devices(&self) -> usize {
        self.devices
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<DesktopInput, RecvTimeoutError> {
        self.rx.recv_timeout(timeout)
    }

    pub fn try_recv(&self) -> Result<DesktopInput, TryRecvError> {
        self.rx.try_recv()
    }
}

/// Session-side display client: writes RGBA frames into the shared frame file
/// and asks the broker to present them.
pub struct DisplayClient {
    width: u32,
    height: u32,
    backend: String,
    sync_mode: String,
    devices: usize,
    frame: File,
    writer: UnixStream,
    reader: BufReader<UnixStream>,
    region: Vec<u8>,
    presented: bool,
}

/// Parsed display banner sent by the broker after accepting the session.
struct Banner {
    width: u32,
    height: u32,
    backend: String,
    sync_mode: String,
    devices: usize,
}

fn parse_banner(line: &str) -> Result<Banner, String> {
    let mut width = None;
    let mut height = None;
    let mut backend = None;
    let mut sync_mode = None;
    let mut devices = None;
    for token in line.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "width" => width = value.parse::<u32>().ok(),
            "height" => height = value.parse::<u32>().ok(),
            "backend" => backend = Some(value.to_string()),
            "sync" => sync_mode = Some(value.to_string()),
            "devices" => devices = value.parse::<usize>().ok(),
            _ => {}
        }
    }
    Ok(Banner {
        width: width.ok_or("banner missing width")?,
        height: height.ok_or("banner missing height")?,
        backend: backend.ok_or("banner missing backend")?,
        sync_mode: sync_mode.ok_or("banner missing sync")?,
        devices: devices.ok_or("banner missing devices")?,
    })
}

impl DisplayClient {
    /// Connect to the broker. Returns the display client and the input client.
    pub fn connect(width: u32, height: u32) -> Result<(Self, InputClient), String> {
        let mut last_error = String::from("no connection attempt");
        for _ in 0..50 {
            match Self::try_connect(width, height) {
                Ok(pair) => return Ok(pair),
                Err(error) => {
                    last_error = error;
                    thread::sleep(Duration::from_millis(20));
                }
            }
        }
        Err(last_error)
    }

    fn try_connect(width: u32, height: u32) -> Result<(Self, InputClient), String> {
        let input_stream = UnixStream::connect(INPUT_SOCK)
            .map_err(|error| format!("connect {INPUT_SOCK}: {error}"))?;
        let display_stream = UnixStream::connect(DISPLAY_SOCK)
            .map_err(|error| format!("connect {DISPLAY_SOCK}: {error}"))?;
        let mut reader = BufReader::new(
            display_stream
                .try_clone()
                .map_err(|error| format!("clone display socket: {error}"))?,
        );
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|error| format!("read display banner: {error}"))?;
        let banner = parse_banner(line.trim()).map_err(|error| format!("{error}: {line:?}"))?;
        if banner.width != width || banner.height != height {
            return Err(format!(
                "broker geometry {}x{} does not match session {width}x{height}",
                banner.width, banner.height
            ));
        }
        let frame = OpenOptions::new()
            .read(true)
            .write(true)
            .open(FRAME_FILE)
            .map_err(|error| format!("open {FRAME_FILE}: {error}"))?;
        let input = InputClient::start(input_stream, banner.devices)?;
        Ok((
            Self {
                width,
                height,
                backend: banner.backend,
                sync_mode: banner.sync_mode,
                devices: banner.devices,
                frame,
                writer: display_stream,
                reader,
                region: Vec::new(),
                presented: false,
            },
            input,
        ))
    }

    pub fn backend(&self) -> &str {
        &self.backend
    }

    pub fn sync_mode(&self) -> &str {
        &self.sync_mode
    }

    pub fn devices(&self) -> usize {
        self.devices
    }

    /// Copy the rendered canvas to the shared frame file, ask the broker to
    /// present it, and wait for its acknowledgement. The checksum is computed
    /// once here and returned for the frame log.
    pub fn present(&mut self, canvas: &Canvas) -> Result<u64, String> {
        self.present_damage(canvas, (0, 0, canvas.width(), canvas.height()))
    }

    /// Present either the full canvas or only the changed rectangle. The first
    /// frame is always sent in full so the broker starts from a known image.
    pub fn present_damage(
        &mut self,
        canvas: &Canvas,
        damage: (u32, u32, u32, u32),
    ) -> Result<u64, String> {
        if canvas.width() != self.width || canvas.height() != self.height {
            return Err(format!(
                "frame {}x{} does not match broker display {}x{}",
                canvas.width(),
                canvas.height(),
                self.width,
                self.height
            ));
        }
        let (mut x, mut y, mut w, mut h) = damage;
        if !self.presented {
            x = 0;
            y = 0;
            w = self.width;
            h = self.height;
        }
        let x = x.min(self.width);
        let y = y.min(self.height);
        let w = w.min(self.width - x);
        let h = h.min(self.height - y);
        if w == 0 || h == 0 {
            return Ok(0);
        }
        let full = x == 0 && y == 0 && w == self.width && h == self.height;
        let checksum;
        if full {
            let data = canvas.data();
            checksum = checksum_bytes(data);
            self.frame
                .seek(SeekFrom::Start(0))
                .map_err(|error| format!("seek frame file: {error}"))?;
            self.frame
                .write_all(data)
                .map_err(|error| format!("write frame file: {error}"))?;
        } else {
            canvas.copy_region_to(&mut self.region, x, y, w, h);
            checksum = checksum_bytes(&self.region);
            self.frame
                .seek(SeekFrom::Start(0))
                .map_err(|error| format!("seek frame file: {error}"))?;
            self.frame
                .write_all(&self.region)
                .map_err(|error| format!("write frame file: {error}"))?;
        }
        let command = if full {
            format!(
                "FRAME {checksum:016x} {} {}\n",
                canvas.width(),
                canvas.height()
            )
        } else {
            format!(
                "FRAME {checksum:016x} {} {} {} {} {} {}\n",
                canvas.width(),
                canvas.height(),
                x,
                y,
                w,
                h
            )
        };
        self.writer
            .write_all(command.as_bytes())
            .map_err(|error| format!("send frame command: {error}"))?;
        let mut response = String::new();
        self.reader
            .read_line(&mut response)
            .map_err(|error| format!("read frame ack: {error}"))?;
        let response = response.trim();
        if response == "ACK" {
            self.presented = true;
            Ok(checksum)
        } else {
            Err(format!("broker rejected frame: {response}"))
        }
    }
}

fn accept_session(listener: &UnixListener, kind: &str) -> Result<UnixStream, String> {
    loop {
        let (stream, _) = listener
            .accept()
            .map_err(|error| format!("accept {kind} connection: {error}"))?;
        let uid = match rustyos_sys::unix_peer_uid(&stream) {
            Ok(uid) => uid,
            Err(error) => {
                log(&format!(
                    "WARN: broker rejected {kind} client: peer uid failed: {error}"
                ));
                continue;
            }
        };
        if uid != SESSION_UID {
            log(&format!(
                "WARN: broker rejected {kind} client uid={uid} expected={SESSION_UID}"
            ));
            continue;
        }
        log(&format!("RUSTYOS_BROKER_ACCEPT kind={kind} uid={uid}"));
        return Ok(stream);
    }
}

fn setup_channels() -> Result<(), String> {
    let _ = fs::create_dir_all(RUN_DIR);
    for path in [FRAME_FILE, INPUT_SOCK, DISPLAY_SOCK, READY_FILE] {
        let _ = fs::remove_file(path);
    }
    let frame = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o660)
        .open(FRAME_FILE)
        .map_err(|error| format!("create {FRAME_FILE}: {error}"))?;
    fs::set_permissions(FRAME_FILE, fs::Permissions::from_mode(0o660))
        .map_err(|error| format!("chmod {FRAME_FILE}: {error}"))?;
    frame
        .set_len(0)
        .map_err(|error| format!("truncate {FRAME_FILE}: {error}"))?;
    Ok(())
}

/// Broker entry point (`rustyos-init --broker <width> <height> <drm|fbdev>`).
/// Never returns: exits the process on setup failure or display disconnect.
pub fn run_broker(args: &[String]) -> i32 {
    let width = args.first().and_then(|v| v.parse::<u32>().ok());
    let height = args.get(1).and_then(|v| v.parse::<u32>().ok());
    let display_drm = match args.get(2).map(String::as_str) {
        Some("drm") => true,
        Some("fbdev") => false,
        _ => {
            log("RUSTYOS_BROKER_FAILED error=\"args need width height drm|fbdev\"");
            return 1;
        }
    };
    let (Some(width), Some(height)) = (width, height) else {
        log("RUSTYOS_BROKER_FAILED error=\"invalid width or height\"");
        return 1;
    };
    let fail_mode = match args.get(3).map(String::as_str) {
        None => None,
        Some(value) => match BrokerFailMode::parse(value) {
            Some(mode) => Some(mode),
            None => {
                log(&format!(
                    "RUSTYOS_BROKER_FAILED error=\"unknown test failure mode {value}\""
                ));
                return 1;
            }
        },
    };
    let uid = effective_uid();
    log(&format!(
        "RUSTYOS_BROKER_START uid={} width={} height={} display={}",
        uid.map(|uid| uid.to_string())
            .unwrap_or_else(|| "unknown".to_string()),
        width,
        height,
        if display_drm { "drm" } else { "fbdev" }
    ));
    if let Some(mode) = fail_mode {
        log(&format!("RUSTYOS_BROKER_TEST_MODE mode={}", mode.as_str()));
    }
    if uid != Some(BROKER_UID) {
        log(&format!(
            "RUSTYOS_BROKER_FAILED error=\"broker must run as uid {BROKER_UID}\""
        ));
        return 1;
    }
    if let Err(error) = rustyos_sys::harden_broker() {
        log(&format!("RUSTYOS_BROKER_FAILED error=\"sandbox: {error}\""));
        return 1;
    }
    let no_new_privs = proc_status_field("NoNewPrivs").unwrap_or_else(|| "unknown".to_string());
    let seccomp_mode = proc_status_field("Seccomp").unwrap_or_else(|| "unknown".to_string());
    let landlock = landlock_probe();
    let seccomp = seccomp_probe();
    let home = home_probe();
    log(&format!(
        "RUSTYOS_BROKER_SANDBOX applied=landlock+seccomp no_new_privs={no_new_privs} seccomp_mode={seccomp_mode} landlock_probe={landlock} seccomp_probe={seccomp} home_probe={home}"
    ));
    if landlock != "blocked"
        || seccomp != "blocked"
        || home != "blocked"
        || no_new_privs != "1"
        || seccomp_mode != "2"
    {
        log("RUSTYOS_BROKER_FAILED error=\"sandbox probes did not confirm the policy\"");
        return 1;
    }
    let Some(mut fb) = wait_for_framebuffer(display_drm) else {
        log("RUSTYOS_BROKER_FAILED error=\"no framebuffer\"");
        return 1;
    };
    let info = *fb.info();
    if info.width != width || info.height != height {
        log(&format!(
            "RUSTYOS_BROKER_FAILED error=\"display geometry {}x{} does not match {width}x{height}\"",
            info.width, info.height
        ));
        return 1;
    }
    let backend = fb.backend().to_string();
    let sync_mode = fb.sync_mode().to_string();
    log(&format!(
        "framebuffer ready: {}x{} stride={} bpp={} backend={} sync={} uptime_ms={}",
        info.width,
        info.height,
        info.stride,
        info.bits_per_pixel,
        backend,
        sync_mode,
        uptime_ms().unwrap_or(0)
    ));

    let hub = InputHub::start(log);
    let devices = hub.devices().len();
    log(&format!("RUSTYOS_INPUT_READY devices={devices}"));

    if let Err(error) = setup_channels() {
        log(&format!("RUSTYOS_BROKER_FAILED error=\"{error}\""));
        return 1;
    }
    let frame_len = (info.width as usize)
        .saturating_mul(info.height as usize)
        .saturating_mul(4);
    let frame_file = match OpenOptions::new().read(true).write(true).open(FRAME_FILE) {
        Ok(file) => file,
        Err(error) => {
            log(&format!(
                "RUSTYOS_BROKER_FAILED error=\"open frame file: {error}\""
            ));
            return 1;
        }
    };
    if let Err(error) = frame_file.set_len(frame_len as u64) {
        log(&format!(
            "RUSTYOS_BROKER_FAILED error=\"size frame file: {error}\""
        ));
        return 1;
    }
    let input_listener = match UnixListener::bind(INPUT_SOCK) {
        Ok(listener) => listener,
        Err(error) => {
            log(&format!(
                "RUSTYOS_BROKER_FAILED error=\"bind {INPUT_SOCK}: {error}\""
            ));
            return 1;
        }
    };
    let display_listener = match UnixListener::bind(DISPLAY_SOCK) {
        Ok(listener) => listener,
        Err(error) => {
            log(&format!(
                "RUSTYOS_BROKER_FAILED error=\"bind {DISPLAY_SOCK}: {error}\""
            ));
            return 1;
        }
    };
    for path in [INPUT_SOCK, DISPLAY_SOCK] {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o660));
    }
    if let Err(error) = fs::write(READY_FILE, b"ready\n") {
        log(&format!(
            "RUSTYOS_BROKER_FAILED error=\"write ready file: {error}\""
        ));
        return 1;
    }
    let _ = fs::set_permissions(READY_FILE, fs::Permissions::from_mode(0o644));
    log(&format!(
        "RUSTYOS_BROKER_READY pid={} frame_bytes={} uptime_ms={}",
        std::process::id(),
        frame_len,
        uptime_ms().unwrap_or(0)
    ));

    let input_stream = match accept_session(&input_listener, "input") {
        Ok(stream) => stream,
        Err(error) => {
            log(&format!("RUSTYOS_BROKER_FAILED error=\"{error}\""));
            return 1;
        }
    };
    let input_thread = thread::Builder::new()
        .name("input-broker".to_string())
        .spawn(move || {
            let mut writer = input_stream;
            // Block until a real input event arrives. The broker must not
            // wake on a timer while the desktop is idle.
            while let Ok(input) = hub.recv() {
                let payload = encode_input(&input);
                let mut packet = Vec::with_capacity(payload.len() + 2);
                packet.extend_from_slice(&(payload.len() as u16).to_le_bytes());
                packet.extend_from_slice(&payload);
                if writer.write_all(&packet).is_err() {
                    break;
                }
            }
        });
    if let Err(error) = input_thread {
        log(&format!(
            "RUSTYOS_BROKER_FAILED error=\"input thread: {error}\""
        ));
        return 1;
    }

    let display_stream = match accept_session(&display_listener, "display") {
        Ok(stream) => stream,
        Err(error) => {
            log(&format!("RUSTYOS_BROKER_FAILED error=\"{error}\""));
            return 1;
        }
    };
    let reader_stream = match display_stream.try_clone() {
        Ok(clone) => clone,
        Err(error) => {
            log(&format!(
                "RUSTYOS_BROKER_FAILED error=\"clone display socket: {error}\""
            ));
            return 1;
        }
    };
    let mut writer = display_stream;
    let mut reader = BufReader::new(reader_stream);
    let banner = format!(
        "READY width={} height={} backend={} sync={} devices={devices}\n",
        info.width, info.height, backend, sync_mode
    );
    if let Err(error) = writer.write_all(banner.as_bytes()) {
        log(&format!(
            "RUSTYOS_BROKER_FAILED error=\"write banner: {error}\""
        ));
        return 1;
    }

    let mut frame_file = frame_file;
    let mut buffer = vec![0u8; frame_len];
    let mut frames = 0u64;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) => {
                log(&format!(
                    "RUSTYOS_BROKER_FAILED error=\"read command: {error}\""
                ));
                return 1;
            }
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line == "QUIT" {
            break;
        }
        let mut parts = line.split_whitespace();
        let command = parts.next().unwrap_or("");
        if command != "FRAME" {
            let _ = writer.write_all(b"ERR unknown-command\n");
            continue;
        }
        let checksum_text = parts.next().unwrap_or("?").to_string();
        let Ok(expected_checksum) = u64::from_str_radix(&checksum_text, 16) else {
            let _ = writer.write_all(b"ERR checksum\n");
            continue;
        };
        let (region_x, region_y, region_w, region_h) =
            match parse_frame_region(&mut parts, info.width, info.height) {
                Ok(region) => region,
                Err(()) => {
                    let _ = writer.write_all(b"ERR geometry\n");
                    continue;
                }
            };
        if let Some(mode) = fail_mode {
            if mode.rejects_present(frames) {
                log(&format!(
                    "RUSTYOS_BROKER_FAIL_INJECT mode={} frames={frames}",
                    mode.as_str()
                ));
                if writer
                    .write_all(b"ERR simulated-present-failure\n")
                    .is_err()
                {
                    break;
                }
                continue;
            }
        }
        let region_len = (region_w as usize)
            .checked_mul(region_h as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| "region size overflow".to_string());
        let read_result = (|| -> Result<(), String> {
            let region_len = region_len?;
            if region_len > buffer.len() {
                return Err("region exceeds frame buffer".to_string());
            }
            frame_file
                .seek(SeekFrom::Start(0))
                .map_err(|error| format!("seek frame file: {error}"))?;
            frame_file
                .read_exact(&mut buffer[..region_len])
                .map_err(|error| format!("read frame file: {error}"))?;
            if checksum_bytes(&buffer[..region_len]) != expected_checksum {
                return Err("frame checksum mismatch".to_string());
            }
            fb.blit_rgba_region(
                region_x,
                region_y,
                region_w,
                region_h,
                &buffer[..region_len],
            )?;
            fb.flush();
            Ok(())
        })();
        match read_result {
            Ok(()) => {
                frames += 1;
                if frames <= 2 || frames.is_multiple_of(60) {
                    log(&format!(
                        "RUSTYOS_BROKER_FRAME frames={frames} checksum={checksum_text} sync={} uptime_ms={}",
                        fb.sync_mode(),
                        uptime_ms().unwrap_or(0)
                    ));
                }
                if writer.write_all(b"ACK\n").is_err() {
                    break;
                }
                if fail_mode == Some(BrokerFailMode::Disconnect) && frames == 1 {
                    log("RUSTYOS_BROKER_FAIL_INJECT mode=disconnect frames=1");
                    break;
                }
            }
            Err(error) => {
                log(&format!("WARN: broker present failed: {error}"));
                let _ = writer.write_all(format!("ERR {error}\n").as_bytes());
            }
        }
    }
    log(&format!(
        "RUSTYOS_BROKER_EXIT frames={frames} uptime_ms={}",
        uptime_ms().unwrap_or(0)
    ));
    0
}

/// Parse the `width height [x y w h]` fields after `FRAME <checksum>`.
/// Returns the full frame rectangle when the optional region is absent.
fn parse_frame_region<'a>(
    parts: &mut impl Iterator<Item = &'a str>,
    width: u32,
    height: u32,
) -> Result<(u32, u32, u32, u32), ()> {
    let Some(line_width) = parts.next().and_then(|v| v.parse::<u32>().ok()) else {
        return Err(());
    };
    let Some(line_height) = parts.next().and_then(|v| v.parse::<u32>().ok()) else {
        return Err(());
    };
    if line_width != width || line_height != height {
        return Err(());
    }
    let Some(optional_x) = parts.next() else {
        return Ok((0, 0, width, height));
    };
    let x = optional_x.parse::<u32>().map_err(|_| ())?;
    let y = parts.next().and_then(|v| v.parse::<u32>().ok()).ok_or(())?;
    let w = parts.next().and_then(|v| v.parse::<u32>().ok()).ok_or(())?;
    let h = parts.next().and_then(|v| v.parse::<u32>().ok()).ok_or(())?;
    if parts.next().is_some()
        || x >= width
        || y >= height
        || w == 0
        || h == 0
        || w > width - x
        || h > height - y
    {
        return Err(());
    }
    Ok((x, y, w, h))
}

/// Encode an input event as the length-prefixed wire packet. Exposed for
/// round-trip tests.
pub fn encode_input_packet(input: &DesktopInput) -> Vec<u8> {
    let payload = encode_input(input);
    let mut packet = Vec::with_capacity(payload.len() + 2);
    packet.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    packet.extend_from_slice(&payload);
    packet
}

/// Decode one wire packet payload. Exposed for round-trip tests.
pub fn decode_input_payload(payload: &[u8]) -> Option<DesktopInput> {
    decode_input(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_events_round_trip() {
        let events = [
            DesktopInput::PointerAbs { x: 0.25, y: 0.75 },
            DesktopInput::PointerRel { dx: -3.5, dy: 8.0 },
            DesktopInput::PointerButton {
                button: MouseButton::Right,
                pressed: true,
            },
            DesktopInput::Wheel { delta: -2 },
            DesktopInput::Key {
                key: Key::Char('q'),
                mods: Modifiers {
                    shift: true,
                    ctrl: false,
                    alt: true,
                },
            },
            DesktopInput::Key {
                key: Key::Left,
                mods: Modifiers::default(),
            },
        ];
        for event in events {
            let packet = encode_input_packet(&event);
            let len = usize::from(u16::from_le_bytes([packet[0], packet[1]]));
            assert_eq!(len, packet.len() - 2);
            let decoded = decode_input_payload(&packet[2..]).expect("decode");
            assert_eq!(decoded, event);
        }
    }

    #[test]
    fn frame_region_accepts_full_and_bounded_regions() {
        let parse = |line: &str| {
            let mut parts = line.split_whitespace();
            parse_frame_region(&mut parts, 1280, 800)
        };
        assert_eq!(parse("1280 800"), Ok((0, 0, 1280, 800)));
        assert_eq!(parse("1280 800 37 44 120 90"), Ok((37, 44, 120, 90)));
        assert_eq!(parse("1280 800 0 0 1280 800"), Ok((0, 0, 1280, 800)));
        assert_eq!(parse("1280 800 1279 799 1 1"), Ok((1279, 799, 1, 1)));
        assert!(parse("1280").is_err());
        assert!(parse("1280 801").is_err());
        assert!(parse("abc 800").is_err());
        assert!(parse("1280 800 1").is_err());
        assert!(parse("1280 800 0 0 10").is_err());
        assert!(parse("1280 800 0 0 10 10 extra").is_err());
        assert!(parse("1280 800 1280 0 1 1").is_err());
        assert!(parse("1280 800 0 800 1 1").is_err());
        assert!(parse("1280 800 1279 799 2 1").is_err());
        assert!(parse("1280 800 0 799 1 2").is_err());
        assert!(parse("1280 800 0 0 0 1").is_err());
        assert!(parse("1280 800 0 0 1 0").is_err());
        assert!(parse("1280 800 0 0 -1 1").is_err());
    }

    #[test]
    fn banner_requires_all_fields() {
        let banner =
            parse_banner("READY width=1280 height=800 backend=drm sync=page-flip devices=4")
                .expect("parse");
        assert_eq!(banner.width, 1280);
        assert_eq!(banner.height, 800);
        assert_eq!(banner.backend, "drm");
        assert_eq!(banner.sync_mode, "page-flip");
        assert_eq!(banner.devices, 4);
        assert!(parse_banner("READY width=1280").is_err());
    }
}
