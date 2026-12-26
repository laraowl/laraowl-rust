fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!(
        "cargo:rustc-env=OWL_RUSTC_VERSION={}",
        rustc_version::version().expect("read rustc version")
    );
}
