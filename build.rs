use std::{fs, path::Path};

fn fingerprint(path: &Path, hash: &mut u64) {
    if path.is_dir() {
        let mut entries = fs::read_dir(path)
            .expect("Read source directory")
            .map(|entry| entry.expect("Read source entry").path())
            .collect::<Vec<_>>();
        entries.sort();
        for entry in entries {
            fingerprint(&entry, hash);
        }
    } else {
        let name = path.to_string_lossy().replace('\\', "/");
        for byte in name
            .bytes()
            .chain([0])
            .chain(fs::read(path).expect("Read source file"))
            .chain([0])
        {
            *hash = (*hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }
}

fn main() {
    // A content identity, not a security checksum; includes uncommitted changes.
    let mut hash = 0xcbf29ce484222325;
    for path in [
        "build.rs",
        "Cargo.toml",
        "Cargo.lock",
        "src",
        "lua",
        "kb/articles",
    ] {
        println!("cargo:rerun-if-changed={path}");
        fingerprint(Path::new(path), &mut hash);
    }
    println!("cargo:rustc-env=DFCOMPANION_SOURCE_FINGERPRINT={hash:016x}");
}
