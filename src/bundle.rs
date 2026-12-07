//! A Windows WANI application package with immutable compiler and model inputs.
use std::fs;
use std::path::Path;

use sha2::Digest;

fn copy_directory(source: &Path, target: &Path) -> std::io::Result<()> {
    fs::create_dir_all(target)?;
    for item in fs::read_dir(source)? {
        let item = item?;
        let destination = target.join(item.file_name());
        if item.file_type()?.is_dir() {
            copy_directory(&item.path(), &destination)?;
        } else {
            fs::copy(item.path(), destination)?;
        }
    }
    Ok(())
}

pub fn create(
    application: &Path,
    model: &Path,
    compiler: &Path,
    output: &Path,
    zig_directory: &Path,
    linker: &Path,
    optimizer: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    if output.exists() {
        return Err("The bundle output directory must not exist".into());
    }
    let files = [
        ("program.wasm", fs::read(application)?),
        ("model.ir", fs::read(model)?),
        ("translator.exe", fs::read(compiler)?),
        (
            "pe-exports.json",
            include_bytes!(concat!(env!("OUT_DIR"), "/pe-exports.json")).to_vec(),
        ),
        (
            "tools/zig/zig.exe",
            fs::read(zig_directory.join("zig.exe"))?,
        ),
        ("tools/wasm-ld.exe", fs::read(linker)?),
        ("tools/wasm-opt.exe", fs::read(optimizer)?),
    ];
    if !files[0].1.starts_with(b"\0asm") || !files[2].1.starts_with(b"MZ") {
        return Err(
            "A WANI package requires a Wasm application and a native Windows translator".into(),
        );
    }
    let mut manifest = String::from("WANI-PE-PACKAGE 2\n");
    for (_, bytes) in &files {
        manifest.push_str(&format!("{:x}\n", sha2::Sha256::digest(bytes)));
    }
    manifest.push_str(&crate::api::catalog().abi);
    manifest.push('\n');
    fs::create_dir_all(output)?;
    copy_directory(zig_directory, &output.join("tools/zig"))?;
    for (name, bytes) in files {
        fs::create_dir_all(output.join(name).parent().unwrap())?;
        fs::write(output.join(name), bytes)?;
    }
    fs::write(output.join("package.txt"), manifest)?;
    Ok(())
}
