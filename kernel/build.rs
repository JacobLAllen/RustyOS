use std::path::{Path, PathBuf};
use std::process::Command;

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
    for name in [
        "hello",
        "fault_read",
        "fault_priv",
        "fault_write",
        "fault_kernel",
        "fault_unmap",
        "fault_mprotect",
        "memtest",
        "exec_start",
        "exec_target",
        "spawn_parent",
        "spawn_exec_parent",
        "spawn_exec_child",
        "wait_child",
        "wait_slow",
    ] {
        build_user_program(&manifest, &out_dir, name);
    }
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
