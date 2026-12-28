fn main() {
    let linker = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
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
