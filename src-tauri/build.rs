fn main() {
    // Google OAuth istemcisi git'te tutulmaz (src-tauri/google_oauth.json,
    // .gitignore'da). Varsa derlemeye gömülür; yoksa Google özellikleri kapalı
    // derlenir.
    println!("cargo:rerun-if-changed=google_oauth.json");
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("google_oauth.json");
    let config = std::fs::read_to_string("google_oauth.json").unwrap_or_else(|_| "{}".to_string());
    std::fs::write(out, config).unwrap();

    tauri_build::build()
}
