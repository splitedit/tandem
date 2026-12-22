// Bakes the server address and the app key into the app when CI builds it, so nobody has to put
// them in a file. They come from the build's environment (GitHub Actions: the TANDEM_API_BASE
// variable and the TANDEM_KEY secret), never from the repo. Each is stored scrambled with a random
// pad made fresh for every build, so neither shows up as readable text in the installed .exe.
use std::io::Write;

fn scrambled(name: &str, value: &str) -> String {
    let bytes = value.as_bytes();
    // A fresh random pad per build (the standard library's randomly seeded hasher, fed the time).
    use std::hash::{BuildHasher, Hasher};
    let seed = std::collections::hash_map::RandomState::new();
    let mut pad = Vec::with_capacity(bytes.len());
    let mut n: u64 = 0;
    while pad.len() < bytes.len() {
        let mut h = seed.build_hasher();
        h.write_u64(n);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        pad.extend_from_slice(&h.finish().to_le_bytes());
        n += 1;
    }
    pad.truncate(bytes.len());
    let data: Vec<u8> = bytes.iter().zip(&pad).map(|(b, p)| b ^ p).collect();
    format!("pub const {name}: (&[u8], &[u8]) = (&{data:?}, &{pad:?});\n")
}

fn main() {
    println!("cargo:rerun-if-env-changed=TANDEM_API_BASE");
    println!("cargo:rerun-if-env-changed=TANDEM_APP_KEY");
    // The target (like aarch64-apple-darwin), so the app can find its bundled helpers by name.
    println!("cargo:rustc-env=TANDEM_TARGET={}", std::env::var("TARGET").unwrap_or_default());
    let base = std::env::var("TANDEM_API_BASE").unwrap_or_default();
    let key = std::env::var("TANDEM_APP_KEY").unwrap_or_default();
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("embedded.rs");
    let mut f = std::fs::File::create(out).expect("write embedded.rs");
    f.write_all(scrambled("BASE", base.trim().trim_end_matches('/')).as_bytes()).unwrap();
    f.write_all(scrambled("KEY", key.trim()).as_bytes()).unwrap();
    tauri_build::build()
}
