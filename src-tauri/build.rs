fn main() {
    // Without this, a new icon does not reach the exe until something else changes.
    println!("cargo:rerun-if-changed=icons");
    tauri_build::build()
}
