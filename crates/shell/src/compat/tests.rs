use super::archive::safe_rel_path;
use super::formats::{parse_apk_manifest, parse_ar, parse_elf_prefix, parse_pe};
use super::*;
use flate2::write::GzEncoder;
use flate2::Compression;
use std::io::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let path = std::env::temp_dir().join(format!(
            "rustyos-compat-{tag}-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst),
            unix_timestamp()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_home_file(home: &Path, relative: &str, data: &[u8]) -> PathBuf {
    let path = home.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir");
    }
    fs::write(&path, data).expect("write file");
    path
}

/// Fake runtime plug-in. Unix runtime discovery requires an execute bit.
fn write_home_runtime(home: &Path, relative: &str) -> PathBuf {
    let path = write_home_file(home, relative, b"");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod runtime");
    }
    path
}

fn tar_gz(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let encoder = GzEncoder::new(Vec::new(), Compression::default());
    let mut builder = tar::Builder::new(encoder);
    for (path, data, mode) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(data.len() as u64);
        header.set_mode(*mode);
        header.set_mtime(0);
        header.set_cksum();
        builder
            .append_data(&mut header, path, *data)
            .expect("tar entry");
    }
    builder.finish().expect("finish tar");
    builder
        .into_inner()
        .expect("tar encoder")
        .finish()
        .expect("finish gz")
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).expect("gzip write");
    encoder.finish().expect("gzip finish")
}

fn ar_member(out: &mut Vec<u8>, name: &str, data: &[u8]) {
    let header = format!(
        "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
        name,
        "0",
        "0",
        "0",
        "100644",
        data.len()
    );
    assert_eq!(header.len(), 60);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(b'\n');
    }
}

fn deb_bytes(control: &str, data_tar_gz: &[u8]) -> Vec<u8> {
    let control_tar_gz = tar_gz(&[("control", control.as_bytes(), 0o644)]);
    let mut out = b"!<arch>\n".to_vec();
    ar_member(&mut out, "debian-binary", b"2.0\n");
    ar_member(&mut out, "control.tar.gz", &control_tar_gz);
    ar_member(&mut out, "data.tar.gz", data_tar_gz);
    out
}

fn fake_pe(machine: u16, subsystem: u16) -> Vec<u8> {
    let mut bytes = vec![0u8; 512];
    bytes[0] = b'M';
    bytes[1] = b'Z';
    bytes[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
    bytes[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
    bytes[0x80 + 24..0x80 + 26].copy_from_slice(&0x20bu16.to_le_bytes());
    bytes[0x80 + 24 + 68..0x80 + 24 + 70].copy_from_slice(&subsystem.to_le_bytes());
    bytes
}

fn fake_elf(interp: Option<&str>) -> Vec<u8> {
    let mut bytes = vec![0u8; 256];
    bytes[..4].copy_from_slice(b"\x7fELF");
    bytes[4] = 2;
    bytes[5] = 1;
    bytes[6] = 1;
    bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&0x3eu16.to_le_bytes());
    bytes[32..40].copy_from_slice(&64u64.to_le_bytes());
    bytes[54..56].copy_from_slice(&56u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&1u16.to_le_bytes());
    if let Some(interp) = interp {
        bytes[64..68].copy_from_slice(&3u32.to_le_bytes());
        bytes[64 + 8..64 + 16].copy_from_slice(&128u64.to_le_bytes());
        let len = interp.len() + 1;
        bytes[64 + 32..64 + 40].copy_from_slice(&(len as u64).to_le_bytes());
        bytes[128..128 + interp.len()].copy_from_slice(interp.as_bytes());
    } else {
        bytes[64..68].copy_from_slice(&1u32.to_le_bytes());
    }
    bytes
}

fn fake_dmg() -> Vec<u8> {
    let mut bytes = vec![0u8; 2048];
    let tail = bytes.len() - 512;
    bytes[tail..tail + 4].copy_from_slice(b"koly");
    bytes[tail + 4..tail + 8].copy_from_slice(&4u32.to_be_bytes());
    bytes[tail + 8..tail + 12].copy_from_slice(&512u32.to_be_bytes());
    bytes[tail + 24..tail + 32].copy_from_slice(&0u64.to_be_bytes());
    bytes[tail + 32..tail + 40].copy_from_slice(&1024u64.to_be_bytes());
    bytes[tail + 40..tail + 48].copy_from_slice(&1024u64.to_be_bytes());
    bytes[tail + 48..tail + 56].copy_from_slice(&512u64.to_be_bytes());
    bytes
}

fn fake_msi() -> Vec<u8> {
    let mut bytes = vec![0u8; 1024];
    bytes[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    bytes
}

fn cpio_newc(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    fn push(out: &mut Vec<u8>, name: &str, data: &[u8], mode: u32) {
        out.extend_from_slice(b"070701");
        let fields = [
            1,
            mode,
            0,
            0,
            1,
            0,
            data.len() as u32,
            0,
            0,
            0,
            0,
            (name.len() + 1) as u32,
            0,
        ];
        for field in fields {
            out.extend_from_slice(format!("{field:08x}").as_bytes());
        }
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        out.extend_from_slice(data);
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }
    let mut out = Vec::new();
    for (name, data, mode) in entries {
        push(&mut out, name, data, *mode);
    }
    push(&mut out, "TRAILER!!!", &[], 0);
    out
}

fn rpm_bytes(name: &str, version: &str, arch: &str, compressor: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 96];
    out[..4].copy_from_slice(&[0xed, 0xab, 0xee, 0xdb]);
    let magic = [0x8e, 0xad, 0xe8, 0x01, 0, 0, 0, 0];
    out.extend_from_slice(&magic);
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    let mut data = Vec::new();
    let mut index = Vec::new();
    let tags = [
        (1000u32, name),
        (1001, version),
        (1022, arch),
        (1124, "cpio"),
        (1125, compressor),
    ];
    for (tag, value) in tags {
        let offset = data.len() as u32;
        data.extend_from_slice(value.as_bytes());
        data.push(0);
        index.extend_from_slice(&tag.to_be_bytes());
        index.extend_from_slice(&6u32.to_be_bytes());
        index.extend_from_slice(&offset.to_be_bytes());
        index.extend_from_slice(&1u32.to_be_bytes());
    }
    out.extend_from_slice(&magic);
    out.extend_from_slice(&(tags.len() as u32).to_be_bytes());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&index);
    out.extend_from_slice(&data);
    out.extend_from_slice(payload);
    out
}

fn axml_document() -> Vec<u8> {
    let strings = [
        "manifest",
        "package",
        "com.example.hello",
        "versionName",
        "2.5",
        "application",
        "label",
        "Hello Droid",
        "uses-permission",
        "name",
        "android.permission.INTERNET",
    ];
    let mut pool_data = Vec::new();
    let mut offsets = Vec::new();
    for text in strings {
        offsets.push(pool_data.len() as u32);
        let units: Vec<u16> = text.encode_utf16().collect();
        pool_data.extend_from_slice(&(units.len() as u16).to_le_bytes());
        for unit in units {
            pool_data.extend_from_slice(&unit.to_le_bytes());
        }
        pool_data.extend_from_slice(&0u16.to_le_bytes());
    }
    let header_size = 28u16;
    let strings_start = header_size as usize + offsets.len() * 4;
    let pool_size = strings_start + pool_data.len();
    let mut pool = Vec::new();
    pool.extend_from_slice(&1u16.to_le_bytes());
    pool.extend_from_slice(&header_size.to_le_bytes());
    pool.extend_from_slice(&(pool_size as u32).to_le_bytes());
    pool.extend_from_slice(&(strings.len() as u32).to_le_bytes());
    pool.extend_from_slice(&0u32.to_le_bytes());
    pool.extend_from_slice(&0u32.to_le_bytes());
    pool.extend_from_slice(&(strings_start as u32).to_le_bytes());
    pool.extend_from_slice(&0u32.to_le_bytes());
    for offset in offsets {
        pool.extend_from_slice(&offset.to_le_bytes());
    }
    pool.extend_from_slice(&pool_data);
    let index_of = |wanted: &str| strings.iter().position(|s| *s == wanted).unwrap() as u32;
    let element = |name: &str, attrs: &[(&str, &str)]| -> Vec<u8> {
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&0x0102u16.to_le_bytes());
        chunk.extend_from_slice(&16u16.to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes());
        chunk.extend_from_slice(&1u32.to_le_bytes());
        chunk.extend_from_slice(&u32::MAX.to_le_bytes());
        chunk.extend_from_slice(&u32::MAX.to_le_bytes());
        chunk.extend_from_slice(&index_of(name).to_le_bytes());
        chunk.extend_from_slice(&20u16.to_le_bytes());
        chunk.extend_from_slice(&20u16.to_le_bytes());
        chunk.extend_from_slice(&(attrs.len() as u16).to_le_bytes());
        chunk.extend_from_slice(&0u16.to_le_bytes());
        chunk.extend_from_slice(&0u16.to_le_bytes());
        chunk.extend_from_slice(&0u16.to_le_bytes());
        for (attr, value) in attrs {
            let value_idx = index_of(value);
            chunk.extend_from_slice(&u32::MAX.to_le_bytes());
            chunk.extend_from_slice(&index_of(attr).to_le_bytes());
            chunk.extend_from_slice(&value_idx.to_le_bytes());
            chunk.extend_from_slice(&8u16.to_le_bytes());
            chunk.push(0);
            chunk.push(0x03);
            chunk.extend_from_slice(&value_idx.to_le_bytes());
        }
        let size = chunk.len() as u32;
        chunk[4..8].copy_from_slice(&size.to_le_bytes());
        chunk
    };
    let elements = [
        element(
            "manifest",
            &[("package", "com.example.hello"), ("versionName", "2.5")],
        ),
        element(
            "uses-permission",
            &[("name", "android.permission.INTERNET")],
        ),
        element("application", &[("label", "Hello Droid")]),
    ];
    let size = 8 + pool.len() + elements.iter().map(Vec::len).sum::<usize>();
    let mut out = Vec::new();
    out.extend_from_slice(&0x0003u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&pool);
    for chunk in elements {
        out.extend_from_slice(&chunk);
    }
    out
}

fn zip_stored(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn slugify_makes_safe_ids() {
    assert_eq!(slugify("Hello RustyOS!"), "hello-rustyos");
    assert_eq!(slugify("  "), "app");
    assert!(valid_id(&slugify("A/B")));
}

#[test]
fn format_detection_covers_requested_types() {
    assert_eq!(
        detect_bytes("app", &fake_elf(None)),
        PackageFormat::LinuxElf
    );
    let mut appimage = fake_elf(None);
    appimage[8..11].copy_from_slice(b"AI\x02");
    assert_eq!(detect_bytes("app", &appimage), PackageFormat::AppImage);
    assert_eq!(
        detect_bytes("app.exe", &fake_pe(0x8664, 3)),
        PackageFormat::WindowsExe
    );
    assert_eq!(
        detect_bytes("app.msi", &fake_msi()),
        PackageFormat::WindowsMsi
    );
    assert_eq!(detect_bytes("app.dmg", &fake_dmg()), PackageFormat::MacDmg);
    assert_eq!(
        detect_bytes(
            "app.apk",
            &zip_stored(&[("AndroidManifest.xml", &axml_document())])
        ),
        PackageFormat::AndroidApk
    );
    assert_eq!(
        detect_bytes("app.apk", &gzip(b"tar data")),
        PackageFormat::LinuxApk
    );
    assert_eq!(detect_bytes("notes.txt", b"hello"), PackageFormat::Unknown);
    assert_eq!(
        detect_bytes("bad.dmg", b"not a dmg"),
        PackageFormat::Unknown
    );
    let mut bad_header = fake_dmg();
    let tail = bad_header.len() - 512;
    bad_header[tail + 8..tail + 12].copy_from_slice(&0u32.to_be_bytes());
    assert_eq!(
        detect_bytes("bad-header.dmg", &bad_header),
        PackageFormat::Unknown
    );
    let mut bad_map = fake_dmg();
    let tail = bad_map.len() - 512;
    bad_map[tail + 40..tail + 48].copy_from_slice(&256u64.to_be_bytes());
    assert_eq!(
        detect_bytes("bad-map.dmg", &bad_map),
        PackageFormat::Unknown
    );
}

#[test]
fn binary_header_parsers_report_architecture() {
    let elf = parse_elf_prefix(&fake_elf(None)).expect("elf");
    assert_eq!(elf.machine_name, "x86-64");
    assert!(elf.interp_known);
    assert!(elf.interp.is_none());
    let dynamic = parse_elf_prefix(&fake_elf(Some("/lib64/ld-linux-x86-64.so.2"))).expect("elf");
    assert_eq!(
        dynamic.interp.as_deref(),
        Some("/lib64/ld-linux-x86-64.so.2")
    );
    let pe = parse_pe(&fake_pe(0x8664, 3)).expect("pe");
    assert_eq!(pe.machine_name, "x86-64");
    assert_eq!(pe.subsystem, 3);
}

#[test]
fn safe_paths_reject_traversal() {
    assert_eq!(
        safe_rel_path("usr/bin/app"),
        Some(PathBuf::from("usr/bin/app"))
    );
    assert_eq!(
        safe_rel_path("./usr/bin/./app"),
        Some(PathBuf::from("usr/bin/app"))
    );
    assert!(safe_rel_path("../evil").is_none());
    assert!(safe_rel_path("usr/../../evil").is_none());
    assert!(safe_rel_path("/etc/passwd").is_none());
    assert!(safe_rel_path("usr\\evil").is_none());
    assert!(safe_rel_path("").is_none());
}

#[test]
fn tar_rejects_path_traversal_and_escaping_symlink() {
    let home = TempDir::new("tar-safety");
    let dest = home.path().join("files");
    fs::create_dir_all(&dest).unwrap();
    for (kind, name, link) in [
        (b'0', "../evil.txt", ""),
        (b'2', "usr/bin/link", "../../../outside"),
    ] {
        let mut block = [0u8; 512];
        let name_bytes = name.as_bytes();
        block[..name_bytes.len()].copy_from_slice(name_bytes);
        block[100..108].copy_from_slice(b"0000755\0");
        block[108..116].copy_from_slice(b"0000000\0");
        block[116..124].copy_from_slice(b"0000000\0");
        let size = if kind == b'0' { 4 } else { 0 };
        let size_text = format!("{size:011o}\0");
        block[124..136].copy_from_slice(size_text.as_bytes());
        let mtime = b"00000000000\0";
        block[136..148].copy_from_slice(mtime);
        block[148..156].copy_from_slice(b"        ");
        block[156] = kind;
        if !link.is_empty() {
            block[157..157 + link.len()].copy_from_slice(link.as_bytes());
        }
        block[257..263].copy_from_slice(b"ustar\0");
        block[263..265].copy_from_slice(b"00");
        let checksum: u32 = block.iter().map(|&byte| byte as u32).sum();
        block[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
        let mut tar = block.to_vec();
        if size > 0 {
            let mut data = vec![0u8; 512];
            data[..4].copy_from_slice(b"evil");
            tar.extend_from_slice(&data);
        }
        tar.extend_from_slice(&[0u8; 1024]);
        let err = extract_tar(Cursor::new(&tar), &dest, false).expect_err("unsafe entry");
        assert!(
            err.contains("unsafe") || err.contains("escapes"),
            "unexpected error: {err}"
        );
        assert!(!home.path().join("evil.txt").exists());
        assert!(!home.path().join("outside").exists());
    }
}

#[test]
fn deb_install_extracts_desktop_entry_and_removes() {
    let home = TempDir::new("deb");
    let script = b"#!/bin/sh\necho hello-deb\n";
    let desktop =
        b"[Desktop Entry]\nType=Application\nName=Hello Deb\nExec=/usr/bin/hello-deb --quiet %U\n";
    let data = tar_gz(&[
        ("usr/bin/hello-deb", script.as_slice(), 0o755),
        (
            "usr/share/applications/hello-deb.desktop",
            desktop.as_slice(),
            0o644,
        ),
    ]);
    let control = "Package: hello-deb\nVersion: 1.2.3\nArchitecture: amd64\nDescription: Demo\n";
    let deb = deb_bytes(control, &data);
    let source = write_home_file(home.path(), "Downloads/hello-deb_1.2.3_amd64.deb", &deb);
    let probe = probe_file(&source);
    assert_eq!(probe.format, PackageFormat::LinuxDeb);
    assert_eq!(probe.backend, Backend::Native);
    let app = install_package(home.path(), &source).expect("install deb");
    assert_eq!(app.id, "hello-deb");
    assert_eq!(app.name, "Hello Deb");
    assert_eq!(app.version, "1.2.3");
    assert_eq!(app.package, "hello-deb");
    assert_eq!(app.exec.as_deref(), Some("usr/bin/hello-deb"));
    assert_eq!(app.args, vec!["--quiet"]);
    assert_eq!(app.backend, Backend::Native);
    assert!(home
        .path()
        .join("Applications/hello-deb/files/usr/bin/hello-deb")
        .is_file());
    let installed = scan_installed(home.path());
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0], app);
    let removed = remove_installed(home.path(), "hello-deb").expect("remove");
    assert_eq!(removed.id, "hello-deb");
    assert!(scan_installed(home.path()).is_empty());
}

#[test]
fn deb_rejects_wrong_arch_and_unsafe_payload() {
    let home = TempDir::new("deb-bad");
    let script: &[u8] = b"#!/bin/sh\necho hi\n";
    let ok_data = tar_gz(&[("usr/bin/hi", script, 0o755)]);
    let arm = deb_bytes(
        "Package: hi\nVersion: 1\nArchitecture: arm64\nDescription: Demo\n",
        &ok_data,
    );
    let arm_path = write_home_file(home.path(), "arm.deb", &arm);
    let err = install_package(home.path(), &arm_path).expect_err("wrong arch");
    assert!(err.contains("arm64"), "{err}");

    let mut block = [0u8; 512];
    block[..12].copy_from_slice(b"../evil-file");
    block[100..108].copy_from_slice(b"0000644\0");
    block[108..116].copy_from_slice(b"0000000\0");
    block[116..124].copy_from_slice(b"0000000\0");
    block[124..136].copy_from_slice(b"00000000004\0");
    block[136..148].copy_from_slice(b"00000000000\0");
    block[148..156].copy_from_slice(b"        ");
    block[156] = b'0';
    block[257..263].copy_from_slice(b"ustar\0");
    block[263..265].copy_from_slice(b"00");
    let checksum: u32 = block.iter().map(|&byte| byte as u32).sum();
    block[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
    let mut evil_tar = block.to_vec();
    let mut data = vec![0u8; 512];
    data[..4].copy_from_slice(b"evil");
    evil_tar.extend_from_slice(&data);
    evil_tar.extend_from_slice(&[0u8; 1024]);
    let evil_gz = gzip(&evil_tar);
    let malicious = deb_bytes(
        "Package: evil\nVersion: 1\nArchitecture: all\nDescription: Demo\n",
        &evil_gz,
    );
    let evil_path = write_home_file(home.path(), "evil.deb", &malicious);
    let err = install_package(home.path(), &evil_path).expect_err("traversal");
    assert!(err.contains("unsafe path"), "{err}");
    let leftovers: Vec<_> = fs::read_dir(home.path().join("Applications"))
        .unwrap()
        .flatten()
        .collect();
    assert!(leftovers.is_empty(), "staging folder was not cleaned up");
}

#[test]
fn rpm_cpio_payload_installs_and_finds_runnable() {
    let home = TempDir::new("rpm");
    let cpio = cpio_newc(&[(
        "./usr/bin/hello-rpm",
        b"#!/bin/sh\necho hello-rpm\n",
        0o100755,
    )]);
    let rpm = rpm_bytes("hello-rpm", "1.0", "x86_64", "gzip", &gzip(&cpio));
    assert_eq!(detect_bytes("hello.rpm", &rpm), PackageFormat::LinuxRpm);
    let source = write_home_file(home.path(), "hello-rpm-1.0-1.x86_64.rpm", &rpm);
    let app = install_package(home.path(), &source).expect("install rpm");
    assert_eq!(app.id, "hello-rpm");
    assert_eq!(app.version, "1.0");
    assert_eq!(app.exec.as_deref(), Some("usr/bin/hello-rpm"));
    assert_eq!(app.backend, Backend::Native);
    assert!(app.notes.iter().any(|note| note.contains("scriptlets")));
}

#[test]
fn zstd_deb_and_rpm_payloads_install() {
    let home = TempDir::new("zstd");
    let deb = include_bytes!("../../assets/zstd-deb_1.0_amd64.deb");
    assert_eq!(detect_bytes("zstd-deb.deb", deb), PackageFormat::LinuxDeb);
    let deb_path = write_home_file(home.path(), "zstd-deb.deb", deb);
    let probe = probe_file(&deb_path);
    assert_eq!(probe.format, PackageFormat::LinuxDeb);
    let app = install_package(home.path(), &deb_path).expect("install zstd deb");
    assert_eq!(app.id, "zstd-deb-test");
    assert_eq!(app.name, "Zstd Deb Test");
    assert_eq!(app.version, "1.0");
    assert_eq!(app.package, "zstd-deb");
    assert_eq!(app.exec.as_deref(), Some("usr/bin/zstd-deb"));
    let script = fs::read_to_string(
        home.path()
            .join("Applications/zstd-deb-test/files/usr/bin/zstd-deb"),
    )
    .expect("zstd deb script");
    assert!(script.contains("hello zstd deb"));

    let rpm = include_bytes!("../../assets/zstd-rpm-1.0-1.x86_64.rpm");
    assert_eq!(detect_bytes("zstd-rpm.rpm", rpm), PackageFormat::LinuxRpm);
    let rpm_path = write_home_file(home.path(), "zstd-rpm-1.0-1.x86_64.rpm", rpm);
    let app = install_package(home.path(), &rpm_path).expect("install zstd rpm");
    assert_eq!(app.id, "zstd-rpm");
    assert_eq!(app.version, "1.0-1");
    assert_eq!(app.exec.as_deref(), Some("usr/bin/zstd-rpm"));
    let script = fs::read_to_string(
        home.path()
            .join("Applications/zstd-rpm/files/usr/bin/zstd-rpm"),
    )
    .expect("zstd rpm script");
    assert!(script.contains("hello zstd rpm"));

    assert!(decompress_by_compressor("zstd", b"not a zstd frame").is_err());
    assert!(decompress_deb_payload("data.tar.zstd", b"not a zstd frame").is_err());
}

#[test]
fn seeded_xz_package_and_windows_sample_are_valid() {
    let home = TempDir::new("samples");
    let xz = welcome_xz_package();
    assert_eq!(
        detect_bytes("Hello-RustyOS-XZ-1.0-linux.deb", xz),
        PackageFormat::LinuxDeb
    );
    let members = parse_ar(xz).expect("xz sample ar archive");
    assert!(members.iter().any(|member| member.name == "control.tar.xz"));
    assert!(members.iter().any(|member| member.name == "data.tar.xz"));

    let exe = welcome_windows_exe();
    assert_eq!(
        detect_bytes("Hello-Windows.exe", exe),
        PackageFormat::WindowsExe
    );
    let info = parse_pe(exe).expect("sample PE header");
    assert_eq!(info.machine_name, "x86-64");
    assert_eq!(info.subsystem, 3);
    let exe_path = write_home_file(home.path(), "Downloads/Hello-Windows.exe", exe);
    let app = install_package(home.path(), &exe_path).expect("install sample exe");
    assert_eq!(app.id, "hello-windows");
    assert_eq!(app.backend, Backend::Wine);
    assert!(app.notes.iter().any(|note| note.contains("Wine")));

    let x86 = write_home_file(home.path(), "Old32.exe", &fake_pe(0x14c, 3));
    let err = install_package(home.path(), &x86).expect_err("32-bit exe");
    assert!(err.contains("x86-64"), "{err}");

    let xz_path = write_home_file(home.path(), "Hello-RustyOS-XZ-1.0-linux.deb", xz);
    assert_eq!(probe_file(&xz_path).format, PackageFormat::LinuxDeb);
    match install_package(home.path(), &xz_path) {
        Ok(app) => {
            assert_eq!(app.id, "hello-rustyos-xz");
            assert_eq!(app.name, "Hello RustyOS XZ");
            assert_eq!(app.exec.as_deref(), Some("usr/bin/hello-rustyos-xz"));
            assert!(app.notes.iter().any(|note| note == UNSIGNED_PACKAGE_NOTE));
            let script = fs::read_to_string(
                home.path()
                    .join("Applications/hello-rustyos-xz/files/usr/bin/hello-rustyos-xz"),
            )
            .expect("xz script installed");
            assert!(script.contains("Hello from RustyOS XZ!"), "{script}");
            assert!(
                script.contains("xz-compressed control and data archives"),
                "{script}"
            );
            remove_installed(home.path(), "hello-rustyos-xz").expect("remove xz");
        }
        // Hosts without an xz tool cannot install xz payloads; the guest
        // uses the bundled /usr/bin/xz.
        Err(error) if error.contains("need the xz tool") => {}
        Err(error) => panic!("install seeded xz deb: {error}"),
    }
}

#[test]
fn seeded_zstd_package_installs() {
    let home = TempDir::new("seeded-zstd");
    let zstd = welcome_zstd_package();
    assert_eq!(
        detect_bytes("Hello-RustyOS-ZSTD-1.0-linux.deb", zstd),
        PackageFormat::LinuxDeb
    );
    let members = parse_ar(zstd).expect("zstd sample ar archive");
    assert!(members
        .iter()
        .any(|member| member.name == "control.tar.zst"));
    assert!(members.iter().any(|member| member.name == "data.tar.zst"));
    let path = write_home_file(
        home.path(),
        "Downloads/Hello-RustyOS-ZSTD-1.0-linux.deb",
        zstd,
    );
    assert_eq!(probe_file(&path).format, PackageFormat::LinuxDeb);
    let app = install_package(home.path(), &path).expect("install seeded zstd deb");
    assert_eq!(app.id, "hello-rustyos-zstd");
    assert_eq!(app.name, "Hello RustyOS ZSTD");
    assert_eq!(app.version, "1.0");
    assert_eq!(app.exec.as_deref(), Some("usr/bin/hello-rustyos-zstd"));
    assert!(app.notes.iter().any(|note| note == UNSIGNED_PACKAGE_NOTE));
    let script = fs::read_to_string(
        home.path()
            .join("Applications/hello-rustyos-zstd/files/usr/bin/hello-rustyos-zstd"),
    )
    .expect("zstd script installed");
    assert!(script.contains("Hello from RustyOS ZSTD!"), "{script}");
    assert!(
        script.contains("zstd-compressed control and data archives"),
        "{script}"
    );
    remove_installed(home.path(), "hello-rustyos-zstd").expect("remove seeded zstd deb");
}

#[test]
fn seeded_rpm_package_installs() {
    let home = TempDir::new("seeded-rpm");
    let rpm = welcome_rpm_package();
    assert_eq!(
        detect_bytes("Hello-RustyOS-RPM-1.0-1.x86_64.rpm", rpm),
        PackageFormat::LinuxRpm
    );
    let path = write_home_file(
        home.path(),
        "Downloads/Hello-RustyOS-RPM-1.0-1.x86_64.rpm",
        rpm,
    );
    assert_eq!(probe_file(&path).format, PackageFormat::LinuxRpm);
    let app = install_package(home.path(), &path).expect("install seeded rpm");
    assert_eq!(app.id, "hello-rustyos-rpm");
    assert_eq!(app.name, "Hello RustyOS RPM");
    assert_eq!(app.version, "1.0-1");
    assert_eq!(app.exec.as_deref(), Some("usr/bin/hello-rustyos-rpm"));
    assert!(app.notes.iter().any(|note| note == UNSIGNED_PACKAGE_NOTE));
    let script = fs::read_to_string(
        home.path()
            .join("Applications/hello-rustyos-rpm/files/usr/bin/hello-rustyos-rpm"),
    )
    .expect("rpm script installed");
    assert!(script.contains("Hello from RustyOS RPM!"), "{script}");
    assert!(script.contains("zstd-compressed cpio payload"), "{script}");
    remove_installed(home.path(), "hello-rustyos-rpm").expect("remove seeded rpm");
}

#[test]
fn seeded_alpine_package_installs() {
    let home = TempDir::new("seeded-alpine");
    let apk = welcome_alpine_package();
    assert_eq!(
        detect_bytes("Hello-RustyOS-Alpine-1.0-r0.apk", apk),
        PackageFormat::LinuxApk
    );
    let path = write_home_file(
        home.path(),
        "Downloads/Hello-RustyOS-Alpine-1.0-r0.apk",
        apk,
    );
    assert_eq!(probe_file(&path).format, PackageFormat::LinuxApk);
    let app = install_package(home.path(), &path).expect("install seeded alpine package");
    assert_eq!(app.id, "hello-rustyos-alpine");
    assert_eq!(app.name, "Hello RustyOS Alpine");
    assert_eq!(app.version, "1.0-r0");
    assert_eq!(app.exec.as_deref(), Some("usr/bin/hello-rustyos-alpine"));
    assert!(app.notes.iter().any(|note| note == UNSIGNED_PACKAGE_NOTE));
    let app_dir = home.path().join("Applications/hello-rustyos-alpine/files");
    let script =
        fs::read_to_string(app_dir.join("usr/bin/hello-rustyos-alpine")).expect("alpine script");
    assert!(script.contains("Hello from RustyOS Alpine!"), "{script}");
    assert!(script.contains("gzip-compressed data archive"), "{script}");
    assert!(!app_dir.join(".PKGINFO").exists());
    assert!(!app_dir.join(".SIGN.RSA.rustyos-test").exists());
    remove_installed(home.path(), "hello-rustyos-alpine").expect("remove seeded alpine package");
}

#[test]
fn guest_test_fixtures_detect_and_fail_as_expected() {
    let home = TempDir::new("guest-fixtures");
    let dir = "Documents/.rustyos-test";

    let bad = write_home_file(
        home.path(),
        &format!("{dir}/bad-appimage.appimage"),
        test_bad_appimage(),
    );
    let probe = probe_file(&bad);
    assert_eq!(probe.format, PackageFormat::AppImage);
    assert!(!probe.notes.iter().any(|note| note.contains("signatures")));
    let err = install_package(home.path(), &bad).expect_err("AppImage is rejected");
    assert!(err.contains("not supported"), "{err}");

    let sleep = write_home_file(
        home.path(),
        &format!("{dir}/Sleep-Windows.exe"),
        test_sleep_windows_exe(),
    );
    let info = parse_pe(test_sleep_windows_exe()).expect("sleep PE header");
    assert_eq!(info.machine, 0x8664);
    assert_eq!(info.subsystem, 3);
    let app = install_package(home.path(), &sleep).expect("install sleep exe");
    assert_eq!(app.id, "sleep-windows");
    assert_eq!(app.backend, Backend::Wine);

    let wine_api = write_home_file(
        home.path(),
        &format!("{dir}/Wine-Api-Probe.exe"),
        test_wine_api_probe_exe(),
    );
    let info = parse_pe(test_wine_api_probe_exe()).expect("Wine API probe PE header");
    assert_eq!(info.machine, 0x8664);
    assert_eq!(info.subsystem, 3);
    let app = install_package(home.path(), &wine_api).expect("install Wine API probe");
    assert_eq!(app.id, "wine-api-probe");
    assert_eq!(app.backend, Backend::Wine);

    let dmg = write_home_file(
        home.path(),
        &format!("{dir}/Test-Darwin.dmg"),
        test_darwin_dmg(),
    );
    assert_eq!(probe_file(&dmg).format, PackageFormat::MacDmg);
    let app = install_package(home.path(), &dmg).expect("stage dmg");
    assert_eq!(app.id, "test-darwin");
    assert_eq!(app.backend, Backend::Darling);
    let err = launch_installed(home.path(), "test-darwin").expect_err("no darling runtime");
    assert!(err.contains("Darling"), "{err}");

    let apk = write_home_file(
        home.path(),
        &format!("{dir}/HelloDroid.apk"),
        test_android_apk(),
    );
    let probe = probe_file(&apk);
    assert_eq!(probe.format, PackageFormat::AndroidApk);
    assert_eq!(probe.backend, Backend::Android);
    let app = install_package(home.path(), &apk).expect("stage android apk");
    assert_eq!(app.id, "hello-droid");
    assert_eq!(app.package, "com.example.hello");
    assert_eq!(app.version, "2.5");
    let err = launch_installed(home.path(), "hello-droid").expect_err("no android runtime");
    assert!(err.contains("Android runtime"), "{err}");

    let msi = write_home_file(
        home.path(),
        &format!("{dir}/Test-MSI.msi"),
        test_msi_package(),
    );
    assert_eq!(probe_file(&msi).format, PackageFormat::WindowsMsi);
    let app = install_package(home.path(), &msi).expect("stage msi");
    assert_eq!(app.id, "test-msi");
    assert_eq!(app.backend, Backend::Wine);
    assert!(app.notes.iter().any(|note| note.contains("msiexec")));
    let err = launch_installed(home.path(), "test-msi").expect_err("msi launch disabled");
    assert!(err.contains("staged only"), "{err}");
}

#[test]
fn linux_package_probes_warn_that_signatures_are_not_verified() {
    let home = TempDir::new("unsigned-notes");
    let zstd = write_home_file(
        home.path(),
        "Downloads/Hello-RustyOS-ZSTD-1.0-linux.deb",
        welcome_zstd_package(),
    );
    let rpm = write_home_file(
        home.path(),
        "Downloads/Hello-RustyOS-RPM-1.0-1.x86_64.rpm",
        welcome_rpm_package(),
    );
    let apk = write_home_file(
        home.path(),
        "Downloads/Hello-RustyOS-Alpine-1.0-r0.apk",
        welcome_alpine_package(),
    );
    for path in [&zstd, &rpm, &apk] {
        let probe = probe_file(path);
        assert!(
            probe.notes.iter().any(|note| note == UNSIGNED_PACKAGE_NOTE),
            "{}: {:?}",
            probe.file_name,
            probe.notes
        );
    }
}

#[test]
fn long_output_is_truncated() {
    let short = "ok".to_string();
    assert_eq!(truncate_output(short.clone()), short);
    let long = "x".repeat(MAX_OUTPUT_BYTES + 100);
    let cut = truncate_output(long);
    assert!(cut.ends_with("\n[output truncated]"), "missing marker");
    assert!(cut.len() <= MAX_OUTPUT_BYTES + "\n[output truncated]".len());
}

#[test]
fn xz_decompress_stops_oversized_output() {
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new("xz")
        .args(["-zc", "-0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let mut stdin = child.stdin.take().expect("xz stdin");
    let feeder = std::thread::spawn(move || {
        let zeros = vec![0u8; 1024 * 1024];
        for _ in 0..129 {
            if stdin.write_all(&zeros).is_err() {
                break;
            }
        }
    });
    let Ok(output) = child.wait_with_output() else {
        let _ = feeder.join();
        return;
    };
    let _ = feeder.join();
    if !output.status.success() || output.stdout.is_empty() {
        return;
    }
    let started = std::time::Instant::now();
    let err = super::archive::xz_decompress(&output.stdout).expect_err("oversized xz payload");
    assert!(err.contains("128 MiB"), "{err}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(30),
        "xz limit took {:?}",
        started.elapsed()
    );
}

#[test]
fn removing_wine_app_deletes_temp_prefix() {
    let home = TempDir::new("wine-cleanup");
    let exe_path = write_home_file(home.path(), "PrefixTool.exe", &fake_pe(0x8664, 3));
    let app = install_package(home.path(), &exe_path).expect("install exe");
    assert_eq!(app.backend, Backend::Wine);
    let prefix = super::wine_prefix_dir(&app.id);
    fs::create_dir_all(prefix.join("drive_c")).expect("create prefix");
    fs::write(prefix.join("system.reg"), b"reg").expect("write prefix file");
    remove_installed(home.path(), &app.id).expect("remove wine app");
    assert!(!prefix.exists(), "Wine prefix was not deleted");
    assert!(!home.path().join(APPS_DIR).join(&app.id).exists());
}

#[test]
fn alpine_apk_installs_and_skips_package_metadata() {
    let home = TempDir::new("apk-alpine");
    let pkginfo = b"pkgname = hello-alpine\npkgver = 3.0\narch = x86_64\npkgdesc = Demo\n";
    // Real Alpine packages are concatenated gzip members: signature, control
    // (.PKGINFO), then data.
    let signature = tar_gz(&[(".SIGN.RSA.test", b"signature".as_slice(), 0o644)]);
    let control = tar_gz(&[(".PKGINFO", pkginfo.as_slice(), 0o644)]);
    let data = tar_gz(&[(
        "usr/bin/hello-alpine",
        b"#!/bin/sh\necho alpine\n".as_slice(),
        0o755,
    )]);
    let mut archive = signature;
    archive.extend_from_slice(&control);
    archive.extend_from_slice(&data);
    let source = write_home_file(home.path(), "hello-alpine-3.0.apk", &archive);
    assert_eq!(probe_file(&source).format, PackageFormat::LinuxApk);
    let app = install_package(home.path(), &source).expect("install alpine");
    assert_eq!(app.id, "hello-alpine");
    assert_eq!(app.version, "3.0");
    assert_eq!(app.package, "hello-alpine");
    assert_eq!(app.exec.as_deref(), Some("usr/bin/hello-alpine"));
    assert!(!home
        .path()
        .join("Applications/hello-alpine/files/.PKGINFO")
        .exists());
}

#[test]
fn alpine_real_pinned_busybox_package_extracts() {
    let apk = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../build/cache/busybox-static-1.38.0-r13.apk");
    if !apk.is_file() {
        return;
    }
    let home = TempDir::new("apk-real");
    let probe = probe_file(&apk);
    assert_eq!(probe.format, PackageFormat::LinuxApk);
    let app = install_package(home.path(), &apk).expect("install pinned Alpine busybox");
    assert_eq!(app.format, PackageFormat::LinuxApk);
    assert_eq!(app.backend, Backend::Native);
    assert!(app.id.starts_with("busybox"), "{}", app.id);
    let exec = app.exec.as_deref().expect("busybox entry");
    let entry = home
        .path()
        .join("Applications")
        .join(&app.id)
        .join("files")
        .join(exec);
    assert!(
        entry.is_file(),
        "missing extracted entry {}",
        entry.display()
    );
    let app_dir = home.path().join("Applications").join(&app.id);
    assert!(!app_dir.join("files/.PKGINFO").exists());
    assert!(!app_dir.join("files/.SIGN.RSA").exists());
    remove_installed(home.path(), &app.id).expect("remove busybox");
}

#[test]
fn scan_installed_requires_manifest_id_to_match_directory() {
    let home = TempDir::new("manifest-mismatch");
    write_home_file(
        home.path(),
        "Applications/alpha/rustyos-app.conf",
        b"id=beta\nname=Alpha\nformat=tar.gz\nbackend=native\n",
    );
    write_home_file(
        home.path(),
        "Applications/beta/rustyos-app.conf",
        b"id=beta\nname=Beta\nformat=tar.gz\nbackend=native\n",
    );
    let listed = scan_installed(home.path());
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].id, "beta");
    assert!(find_installed(home.path(), "alpha").is_none());
    assert!(remove_installed(home.path(), "alpha").is_err());
    assert!(home
        .path()
        .join("Applications/beta/rustyos-app.conf")
        .is_file());
    assert!(home
        .path()
        .join("Applications/alpha/rustyos-app.conf")
        .is_file());
}

#[test]
fn android_apk_parses_manifest_and_needs_runtime() {
    let home = TempDir::new("apk-android");
    let manifest = axml_document();
    let apk = zip_stored(&[
        ("AndroidManifest.xml", &manifest),
        ("classes.dex", b"dex\n"),
    ]);
    let info = parse_apk_manifest(&apk).expect("manifest");
    assert_eq!(info.package, "com.example.hello");
    assert_eq!(info.version_name, "2.5");
    assert_eq!(info.label, "Hello Droid");
    assert_eq!(info.permissions, vec!["android.permission.INTERNET"]);
    let source = write_home_file(home.path(), "HelloDroid.apk", &apk);
    let probe = probe_file(&source);
    assert_eq!(probe.format, PackageFormat::AndroidApk);
    assert_eq!(probe.backend, Backend::Android);
    let app = install_package(home.path(), &source).expect("install apk");
    assert_eq!(app.id, "hello-droid");
    assert_eq!(app.name, "Hello Droid");
    assert_eq!(app.version, "2.5");
    assert_eq!(app.package, "com.example.hello");
    assert_eq!(app.backend, Backend::Android);
    let err = launch_installed(home.path(), "hello-droid").expect_err("no runtime");
    assert!(err.contains("Android runtime"), "{err}");
    // Runtime plug-in discovery finds an ADB binary in the runtime folder.
    let adb = write_home_runtime(home.path(), ".local/share/rustyos/runtimes/android/bin/adb");
    let status = runtime_statuses(home.path());
    let android = status
        .iter()
        .find(|item| item.backend == Backend::Android)
        .unwrap();
    assert!(android.available);
    assert_eq!(android.executable.as_deref(), Some(adb.as_path()));
}

#[test]
fn windows_msi_and_dmg_stage_for_their_runtimes() {
    let home = TempDir::new("staged");
    let exe_path = write_home_file(home.path(), "Tool.exe", &fake_pe(0x8664, 3));
    let probe = probe_file(&exe_path);
    assert_eq!(probe.format, PackageFormat::WindowsExe);
    assert_eq!(probe.backend, Backend::Wine);
    assert!(probe.summary.contains("x86-64"), "{}", probe.summary);
    let exe_app = install_package(home.path(), &exe_path).expect("install exe");
    assert_eq!(exe_app.backend, Backend::Wine);
    assert!(exe_app.exec.is_none());
    let err = launch_installed(home.path(), &exe_app.id).expect_err("no wine");
    assert!(err.contains("Wine"), "{err}");

    let msi_path = write_home_file(home.path(), "Setup.msi", &fake_msi());
    let msi_probe = probe_file(&msi_path);
    assert!(msi_probe.notes.iter().any(|note| note.contains("disabled")));
    let msi_app = install_package(home.path(), &msi_path).expect("install msi");
    assert_eq!(msi_app.format, PackageFormat::WindowsMsi);
    assert_eq!(msi_app.backend, Backend::Wine);
    assert_eq!(msi_app.id, "setup");
    assert!(msi_app.notes.iter().any(|note| note.contains("disabled")));
    let err = launch_installed(home.path(), "setup").expect_err("msi launch disabled");
    assert!(err.contains("staged only"), "{err}");
    assert!(err.contains("disabled"), "{err}");

    let dmg_path = write_home_file(home.path(), "Fancy.dmg", &fake_dmg());
    let dmg_probe = probe_file(&dmg_path);
    assert_eq!(dmg_probe.format, PackageFormat::MacDmg);
    assert_eq!(dmg_probe.backend, Backend::Darling);
    let dmg_app = install_package(home.path(), &dmg_path).expect("install dmg");
    assert_eq!(dmg_app.backend, Backend::Darling);
    assert_eq!(dmg_app.id, "fancy");
    let err = launch_installed(home.path(), "fancy").expect_err("no darling");
    assert!(err.contains("Darling"), "{err}");

    write_home_runtime(home.path(), ".local/share/rustyos/runtimes/wine/bin/wine");
    write_home_runtime(
        home.path(),
        ".local/share/rustyos/runtimes/darling/bin/darling",
    );
    let status = runtime_statuses(home.path());
    assert!(
        status
            .iter()
            .find(|item| item.backend == Backend::Wine)
            .unwrap()
            .available
    );
    assert!(
        status
            .iter()
            .find(|item| item.backend == Backend::Darling)
            .unwrap()
            .available
    );
}

#[test]
fn elf_install_and_dynamic_linker_preflight() {
    let home = TempDir::new("elf");
    let static_src = write_home_file(home.path(), "StaticHello", &fake_elf(None));
    let app = install_package(home.path(), &static_src).expect("install elf");
    assert_eq!(app.id, "statichello");
    assert_eq!(app.format, PackageFormat::LinuxElf);
    assert_eq!(app.exec.as_deref(), Some("StaticHello"));
    assert!(app
        .notes
        .iter()
        .any(|note| note.contains("Statically linked")));
    let installed_bin = home
        .path()
        .join("Applications/statichello/files/StaticHello");
    assert!(installed_bin.is_file());
    preflight_native_executable(&installed_bin).expect("static ELF is runnable");

    let dyn_src = write_home_file(
        home.path(),
        "DynamicHello",
        &fake_elf(Some("/lib64/ld-rustyos-missing.so.2")),
    );
    let dyn_app = install_package(home.path(), &dyn_src).expect("install dynamic elf");
    assert_eq!(dyn_app.id, "dynamichello");
    let dyn_bin = home
        .path()
        .join("Applications/dynamichello/files/DynamicHello");
    let err = preflight_native_executable(&dyn_bin).expect_err("missing linker");
    assert!(err.contains("dynamic linker"), "{err}");
}

#[test]
fn approved_files_are_validated_revoked_and_used_by_launch_policy() {
    let home = TempDir::new("approvals");
    let bytes = sandbox_probe_package().expect("build sandbox probe");
    let source = write_home_file(
        home.path(),
        "Documents/.rustyos-test/SandboxProbe-1.0-linux.tar.gz",
        &bytes,
    );
    let app = install_package(home.path(), &source).expect("install sandbox probe");
    assert_eq!(app.id, "sandbox-probe");
    assert_eq!(app.exec.as_deref(), Some("usr/bin/sandbox-probe"));
    assert!(app.approved_files.is_empty());
    let script = fs::read_to_string(
        home.path()
            .join("Applications/sandbox-probe/files/usr/bin/sandbox-probe"),
    )
    .expect("probe script");
    assert!(script.contains("rustyos-sandbox-secret.txt"), "{script}");
    assert!(script.contains("rustyos-approved.txt"), "{script}");
    assert!(script.contains("command -v"), "{script}");
    assert!(script.contains("${0%/*}"), "{script}");

    let note = write_home_file(
        home.path(),
        "Documents/rustyos-approved.txt",
        b"approved-ok\n",
    );
    let approved = approve_path(
        home.path(),
        "sandbox-probe",
        Path::new("Documents/rustyos-approved.txt"),
    )
    .expect("approve relative path");
    assert_eq!(
        approved.approved_files,
        vec!["Documents/rustyos-approved.txt"]
    );
    let duplicate = approve_path(home.path(), "sandbox-probe", &note).expect("approve absolute");
    assert_eq!(duplicate.approved_files.len(), 1);
    let manifest = fs::read_to_string(
        home.path()
            .join("Applications/sandbox-probe/rustyos-app.conf"),
    )
    .expect("manifest");
    assert!(
        manifest.contains("allow=Documents/rustyos-approved.txt"),
        "{manifest}"
    );
    assert_eq!(
        parse_manifest(&manifest).expect("parse manifest"),
        duplicate
    );

    let policy = launch_policy(home.path(), "sandbox-probe").expect("launch policy");
    assert_eq!(policy.app_id, "sandbox-probe");
    assert_eq!(
        policy.approved_reads,
        vec![fs::canonicalize(&note).expect("canonical note")]
    );
    assert!(!policy.allow_unix_sockets);
    assert_eq!(policy.tmp_dir, app_tmp_dir("sandbox-probe"));

    let outside_home = TempDir::new("outside");
    let outside = write_home_file(outside_home.path(), "secret.txt", b"secret");
    let err = approve_path(home.path(), "sandbox-probe", &outside).expect_err("outside");
    assert!(err.contains("inside your home"), "{err}");
    let other_app = write_home_file(
        home.path(),
        "Applications/other/rustyos-app.conf",
        b"id=other\n",
    );
    let err = approve_path(home.path(), "sandbox-probe", &other_app).expect_err("apps");
    assert!(err.contains("Applications"), "{err}");
    let err =
        approve_path(home.path(), "sandbox-probe", Path::new("Documents")).expect_err("directory");
    assert!(err.contains("regular file"), "{err}");
    let err = approve_path(
        home.path(),
        "sandbox-probe",
        Path::new("Documents/missing.txt"),
    )
    .expect_err("missing");
    assert!(err.contains("does not exist"), "{err}");

    let revoked = revoke_path(home.path(), "sandbox-probe", &note).expect("revoke");
    assert!(revoked.approved_files.is_empty());
    assert!(launch_policy(home.path(), "sandbox-probe")
        .expect("policy after revoke")
        .approved_reads
        .is_empty());
    let err = revoke_path(home.path(), "sandbox-probe", &note).expect_err("revoke twice");
    assert!(err.contains("not approved"), "{err}");

    // A deleted approved file can still be revoked by its path.
    approve_path(home.path(), "sandbox-probe", &note).expect("approve again");
    fs::remove_file(&note).expect("delete approved file");
    assert!(launch_policy(home.path(), "sandbox-probe")
        .expect("policy with deleted file")
        .approved_reads
        .is_empty());
    let revoked = revoke_path(home.path(), "sandbox-probe", &note).expect("revoke deleted");
    assert!(revoked.approved_files.is_empty());
}

#[test]
fn installed_app_launch_uses_sandbox_helper_profile() {
    let program = Path::new("/home/rusty/Applications/demo/files/usr/bin/demo");
    let args = vec!["--flag".to_string(), "value".to_string()];
    assert_eq!(
        helper_launch_args("demo", program, &args),
        vec![
            "--app-sandbox".to_string(),
            "installed".to_string(),
            "demo".to_string(),
            program.to_string_lossy().to_string(),
            "--flag".to_string(),
            "value".to_string(),
        ]
    );
}

#[test]
fn welcome_package_scans_installs_and_cleans_up() {
    let home = TempDir::new("welcome");
    let bytes = welcome_package().expect("build sample package");
    let path = write_home_file(
        home.path(),
        "Downloads/Hello-RustyOS-1.0-linux.tar.gz",
        &bytes,
    );
    assert_eq!(detect_file(&path), PackageFormat::LinuxTarGz);
    let probes = scan_packages(home.path());
    assert_eq!(probes.len(), 1);
    assert_eq!(probes[0].format, PackageFormat::LinuxTarGz);
    let app = install_package(home.path(), &path).expect("install sample");
    assert_eq!(app.id, "hello-rustyos");
    assert_eq!(app.name, "Hello RustyOS");
    assert_eq!(app.exec.as_deref(), Some("usr/bin/hello-rustyos"));
    assert!(app.args.is_empty());
    assert!(!app.notes.iter().any(|note| note.contains("No runnable")));
    assert_eq!(app.source_sha256.len(), 64);
    assert!(home
        .path()
        .join("Applications/hello-rustyos/files/usr/bin/hello-rustyos")
        .is_file());
    // Installing again replaces the existing app directory.
    let again = install_package(home.path(), &path).expect("reinstall sample");
    assert_eq!(again.id, app.id);
    assert_eq!(scan_installed(home.path()).len(), 1);
    let manifest = fs::read_to_string(
        home.path()
            .join("Applications/hello-rustyos/rustyos-app.conf"),
    )
    .expect("manifest");
    assert_eq!(parse_manifest(&manifest).expect("parse manifest"), again);
    remove_installed(home.path(), "Hello RustyOS").expect("remove by name");
    assert!(scan_installed(home.path()).is_empty());
    assert!(!home.path().join("Applications/hello-rustyos").exists());
}

#[test]
fn unknown_or_unsupported_packages_fail_cleanly() {
    let home = TempDir::new("errors");
    let text = write_home_file(home.path(), "notes.txt", b"hello");
    let err = install_package(home.path(), &text).expect_err("unknown");
    assert!(err.contains("unrecognized"), "{err}");
    let mut appimage = fake_elf(None);
    appimage[8..11].copy_from_slice(b"AI\x02");
    let image = write_home_file(home.path(), "Tool.AppImage", &appimage);
    assert_eq!(probe_file(&image).format, PackageFormat::AppImage);
    let err = install_package(home.path(), &image).expect_err("appimage");
    assert!(err.contains("not supported"), "{err}");
    let mut arm_elf = fake_elf(None);
    arm_elf[18..20].copy_from_slice(&0xb7u16.to_le_bytes());
    let arm = write_home_file(home.path(), "ArmTool", &arm_elf);
    let err = install_package(home.path(), &arm).expect_err("arm elf");
    assert!(err.contains("AArch64"), "{err}");
    let probes = scan_packages(home.path());
    assert!(probes
        .iter()
        .any(|probe| probe.format == PackageFormat::AppImage));
    assert!(probes
        .iter()
        .any(|probe| probe.format == PackageFormat::LinuxElf));
    assert!(scan_installed(home.path()).is_empty());
}

#[cfg(unix)]
#[test]
fn timeout_kills_child_process_group() {
    use std::process::Command;
    use std::time::{Duration, Instant};
    let dir = TempDir::new("process-group");
    let pid_file = dir.path().join("child.pid");
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg("sleep 30 & echo $! > \"$1\"; wait")
        .arg("sh")
        .arg(&pid_file);
    let started = Instant::now();
    let (exit_code, timed_out, _) = run_bounded(command, Duration::from_millis(300)).unwrap();
    assert!(timed_out, "command should time out");
    assert_eq!(exit_code, None);
    assert!(started.elapsed() < Duration::from_secs(5));
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .expect("child pid file")
        .trim()
        .parse()
        .expect("child pid");
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let alive = rustyos_sys::process_is_alive(pid)
            && std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .map(|stat| {
                    !stat
                        .split(')')
                        .nth(1)
                        .is_some_and(|rest| rest.trim_start().starts_with('Z'))
                })
                .unwrap_or(false);
        if !alive || Instant::now() >= deadline {
            assert!(!alive, "background child {pid} survived the timeout");
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
