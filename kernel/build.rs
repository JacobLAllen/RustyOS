fn main() {
    let linker = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("linker.ld")
        .to_string_lossy()
        .replace('\\', "/");
    println!("cargo:rustc-link-arg=-T{linker}");
    println!("cargo:rustc-link-arg=-static");
    println!("cargo:rustc-link-arg=-no-pie");
    println!("cargo:rerun-if-changed=linker.ld");
}
