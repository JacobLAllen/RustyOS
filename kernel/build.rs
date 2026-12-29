use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "src/store_format.rs"]
mod store_format;

use store_format::{
    crc32, valid_name, ENTRY_SIZE, HEADER_SIZE, KIND_PROGRAM, MAGIC, MAX_FILES, MAX_FILE_SIZE,
    MAX_STORE_BYTES, NAME_BYTES, VERSION,
};

fn build_program_store(programs: &[(String, Vec<u8>)]) -> Vec<u8> {
    assert!(!programs.is_empty(), "program store is empty");
    assert!(
        programs.len() <= MAX_FILES as usize,
        "program store has too many files"
    );
    let directory_bytes = HEADER_SIZE + programs.len() * ENTRY_SIZE;
    let data_bytes: usize = programs.iter().map(|(_, data)| data.len()).sum();
    let total = directory_bytes + data_bytes;
    assert!(
        total as u64 <= MAX_STORE_BYTES,
        "program store exceeds the size cap"
    );
    let mut image = vec![0u8; total];
    image[0..8].copy_from_slice(&MAGIC);
    image[8..12].copy_from_slice(&VERSION.to_le_bytes());
    image[12..16].copy_from_slice(&(HEADER_SIZE as u32).to_le_bytes());
    image[16..20].copy_from_slice(&(ENTRY_SIZE as u32).to_le_bytes());
    image[20..24].copy_from_slice(&(programs.len() as u32).to_le_bytes());
    image[24..32].copy_from_slice(&(total as u64).to_le_bytes());
    let mut data_offset = directory_bytes;
    let mut previous_name: Option<&str> = None;
    for (index, (name, data)) in programs.iter().enumerate() {
        assert!(
            valid_name(name.as_bytes()),
            "program name '{name}' is invalid"
        );
        if let Some(previous) = previous_name {
            assert!(previous < name.as_str(), "program names must be sorted");
        }
        previous_name = Some(name);
        assert!(
            !data.is_empty() && data.len() <= MAX_FILE_SIZE as usize,
            "program '{name}' has an invalid size"
        );
        let entry = HEADER_SIZE + index * ENTRY_SIZE;
        image[entry..entry + name.len()].copy_from_slice(name.as_bytes());
        let offset_field = entry + NAME_BYTES;
        image[offset_field..offset_field + 4].copy_from_slice(&(data_offset as u32).to_le_bytes());
        image[offset_field + 4..offset_field + 8]
            .copy_from_slice(&(data.len() as u32).to_le_bytes());
        image[offset_field + 8..offset_field + 12].copy_from_slice(&crc32(data).to_le_bytes());
        image[offset_field + 12..offset_field + 16].copy_from_slice(&KIND_PROGRAM.to_le_bytes());
        image[data_offset..data_offset + data.len()].copy_from_slice(data);
        data_offset += data.len();
    }
    assert_eq!(data_offset, total);
    image
}

fn build_user_program(manifest: &Path, out_dir: &Path, name: &str) {
    let source = manifest.join("user").join(format!("{name}.rs"));
    let linker_script = manifest.join("user").join("user.ld");
    let output = out_dir.join(format!("{name}.elf"));
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-changed={}", linker_script.display());
    let status = Command::new(rustc)
        .arg("--edition=2021")
        .arg("--crate-type=bin")
        .arg(format!("--crate-name={name}"))
        .arg("--target=x86_64-unknown-none")
        .arg("-C")
        .arg("opt-level=z")
        .arg("-C")
        .arg("panic=abort")
        .arg("-C")
        .arg("relocation-model=static")
        .arg("-C")
        .arg("linker=rust-lld")
        .arg("-C")
        .arg(format!("link-arg=-T{}", linker_script.display()))
        .arg("-C")
        .arg("link-arg=-static")
        .arg("-C")
        .arg("link-arg=-no-pie")
        .arg("-o")
        .arg(&output)
        .arg(&source)
        .output();
    match status {
        Ok(result) if result.status.success() => {}
        Ok(result) => {
            panic!(
                "failed to build user program {name}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        Err(error) => panic!("failed to run rustc for user program {name}: {error}"),
    }
    assert!(
        output.is_file(),
        "user program {name} did not produce {}",
        output.display()
    );
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let shared = manifest.join("user").join("sys.rs");
    println!("cargo:rerun-if-changed={}", shared.display());
    for name in store_format::PROGRAM_NAMES {
        build_user_program(&manifest, &out_dir, name);
    }
    let mut programs: Vec<(String, Vec<u8>)> = store_format::PROGRAM_NAMES
        .iter()
        .map(|name| {
            let path = out_dir.join(format!("{name}.elf"));
            let data = std::fs::read(&path)
                .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
            (name.to_string(), data)
        })
        .collect();
    programs.sort_by(|first, second| first.0.cmp(&second.0));
    let store = build_program_store(&programs);
    let profile_dir = out_dir
        .ancestors()
        .nth(4)
        .expect("OUT_DIR must be inside the cargo profile directory");
    let store_path = profile_dir.join("programs.rfs");
    std::fs::write(&store_path, &store)
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", store_path.display()));
    let linker = manifest
        .join("linker.ld")
        .to_string_lossy()
        .replace('\\', "/");
    println!("cargo:rustc-link-arg=-T{linker}");
    println!("cargo:rustc-link-arg=-static");
    println!("cargo:rustc-link-arg=-no-pie");
    println!("cargo:rerun-if-changed=linker.ld");
    println!("cargo:rustc-check-cfg=cfg(rustyos_fatal_fault_test)");
    println!("cargo:rustc-check-cfg=cfg(rustyos_panic_screen_test)");
    println!("cargo:rerun-if-env-changed=RUSTYOS_KERNEL_FAULT_TEST");
    match std::env::var("RUSTYOS_KERNEL_FAULT_TEST").as_deref() {
        Ok("1") => println!("cargo:rustc-cfg=rustyos_fatal_fault_test"),
        Ok("panic") => println!("cargo:rustc-cfg=rustyos_panic_screen_test"),
        _ => {}
    }
}
