use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[cfg(windows)]
extern crate winres;

/// Copy the WebView2Loader.dll to the target directory for 64-bit Windows GNU
/// builds.
///
/// This is needed with the Gnu toolchain because it links to this DLL, which
/// must be deployed along with the executable. If the DLL is missing at
/// runtime, the OS loader will fail to run the program without any useful
/// diagnostic message.
///
/// The MSVC toolchain links against a static version of the loader library and
/// does not need the extra binary file for deployment.
///
/// Note that what this function does violates the usual Cargo convention of not
/// modifying the target directory directly. However, the Rust build tools don't
/// offer a better solution to this problem, and this is cleaner than wrapping
/// the build in a script.
///
fn copy_webview2_loader() {
    // Copy WebView2Loader.dll only for supported Windows GNU targets.
    let target = env::var("TARGET").unwrap();

    let arch = match target.as_str() {
        "i686-pc-windows-gnu" => "x86",
        "x86_64-pc-windows-gnu" => "x64",
        "aarch64-pc-windows-gnullvm" => "arm64",
        _ => return,
    };

    const DLL: &str = "WebView2Loader.dll";
    let source = format!("bin/{arch}/{DLL}");
    println!("cargo:rerun-if-changed={source}");

    let project_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let source = project_dir.join(source);

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());

    // Find the Cargo build directory, regardless of whether
    // the layout is build/<hash>/out or build/<crate>/<hash>/out.
    let target_dir = out_dir
        .ancestors()
        .find(|path| path.file_name() == Some(std::ffi::OsStr::new("build")))
        .and_then(|path| path.parent())
        .expect("Unexpected Cargo OUT_DIR layout");
    let destination = target_dir.join(DLL);

    fs::copy(&source, &destination).unwrap_or_else(|e| {
        panic!(
            "Failed to copy {} to {}: {e}",
            source.display(),
            destination.display()
        )
    });
}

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

/// Embed favicon.ico as the executable's Win32 icon resource on Windows.
/// This sets the icon shown in Windows Explorer. Best-effort: logs a warning
/// on failure (e.g. no resource compiler available on GNU toolchains).
fn embed_windows_icon() {
    if env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() != "windows" {
        return;
    }
    println!("cargo:rerun-if-changed=src/web/static/favicon.ico");
    let mut res = winres::WindowsResource::new();
    res.set_icon("src/web/static/favicon.ico");
    if let Err(e) = res.compile() {
        println!("cargo:warning=Could not embed Windows icon resource: {e}");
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
    copy_webview2_loader();
    embed_windows_icon();
}
