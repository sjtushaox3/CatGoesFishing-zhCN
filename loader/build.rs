fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let def_path = format!("{}\\version.def", manifest_dir);
    println!("cargo:rustc-cdylib-link-arg={}", def_path);
    println!("cargo:rerun-if-changed=version.def");
}
