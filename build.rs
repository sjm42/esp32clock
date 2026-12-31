// build.rs
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

use flate2::{Compression, write::GzEncoder};

#[path = "src/zones.rs"]
mod zones;

fn main() -> anyhow::Result<()> {
    let _ = build_data::set_GIT_BRANCH();
    let _ = build_data::set_GIT_COMMIT();
    let _ = build_data::set_SOURCE_TIMESTAMP();
    let _ = build_data::set_RUSTC_VERSION();
    let _ = build_data::no_debug_rebuilds();

    // Necessary because of this issue: https://github.com/rust-lang/cargo/issues/9641
    // see also https://github.com/rust-lang/cargo/issues/9554

    embuild::build::CfgArgs::output_propagated("ESP_IDF")?;
    embuild::build::LinkArgs::output_propagated("ESP_IDF")?;
    build_static_assets(&PathBuf::from(env::var("OUT_DIR")?))?;

    Ok(())
}

fn build_static_assets(out_dir: &Path) -> anyhow::Result<()> {
    compress_asset("static/index.html", out_dir.join("index.html.gz"))?;
    compress_asset("static/form.js", out_dir.join("form.js.gz"))?;
    compress_asset("static/index.css", out_dir.join("index.css.gz"))?;
    compress_asset("static/favicon.ico", out_dir.join("favicon.ico.gz"))?;

    // The page offers the same zones that the firmware knows. Names and rules hold no quotes or backslashes.
    println!("cargo:rerun-if-changed=src/zones.rs");
    let zones: Vec<String> = zones::ZONES
        .iter()
        .map(|(name, rule)| format!("[\"{name}\",\"{rule}\"]"))
        .collect();
    let script = format!("const TIME_ZONES = [{}];\n", zones.join(","));
    compress(script.as_bytes(), out_dir.join("zones.js.gz"))?;
    Ok(())
}

fn compress_asset(src: &str, dst: PathBuf) -> anyhow::Result<()> {
    println!("cargo:rerun-if-changed={src}");

    compress(&fs::read(src)?, dst)
}

fn compress(bytes: &[u8], dst: PathBuf) -> anyhow::Result<()> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(bytes)?;
    let compressed = encoder.finish()?;
    fs::write(dst, compressed)?;
    Ok(())
}
// EOF
