fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    for (name, value) in std::env::vars() {
        if name.starts_with("CARGO") || name.starts_with("RUST") || name == "PWD" || name == "OUT_DIR" {
            println!("cargo:warning={name}={value}");
        }
    }
    println!("cargo:warning=cwd={}", std::env::current_dir().unwrap().display());
}
