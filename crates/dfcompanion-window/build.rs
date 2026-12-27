use std::{fs, io::BufReader, path::PathBuf};

extern crate png;

fn main() {
    // Relative to this crate's root, the PNG lives in the workspace root.
    const ICON_PNG: &str = "../../src/web/static/icon-32.png";
    println!("cargo:rerun-if-changed={ICON_PNG}");

    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let rgba_path = out_dir.join("icon-32.rgba");

    match decode_png_to_rgba(ICON_PNG) {
        Ok(rgba) => fs::write(&rgba_path, &rgba)
            .unwrap_or_else(|e| panic!("Could not write icon RGBA: {e}")),
        Err(e) => println!("cargo:warning=Could not decode icon PNG: {e}"),
    }
}

fn decode_png_to_rgba(path: &str) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let decoder = png::Decoder::new(BufReader::new(file));
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let buf_size = reader
        .output_buffer_size()
        .ok_or("Could not determine PNG output buffer size")?;
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let bytes = &buf[..info.buffer_size()];
    match info.color_type {
        png::ColorType::Rgba => Ok(bytes.to_vec()),
        png::ColorType::Rgb => Ok(bytes
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect()),
        other => Err(format!("Unsupported PNG color type: {other:?}")),
    }
}
