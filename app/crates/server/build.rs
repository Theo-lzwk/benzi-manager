use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

fn collect(root: &Path, dir: &Path, items: &mut Vec<String>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let ty = entry.file_type()?;
        if ty.is_dir() {
            collect(root, &path, items)?
        } else if ty.is_file() {
            let name = path
                .strip_prefix(root)
                .map_err(io::Error::other)?
                .to_string_lossy()
                .replace('\\', "/");
            items.push(format!(
                "({name:?},include_bytes!({:?})),",
                path.to_string_lossy()
            ))
        }
    }
    Ok(())
}
fn main() -> io::Result<()> {
    let dir = Path::new("../../ui/dist-mobile");
    println!("cargo:rerun-if-changed=../../ui/dist-mobile");
    let mut items = Vec::new();
    if dir.is_dir() {
        let root = dir.canonicalize()?;
        collect(&root, &root, &mut items)?;
    }
    items.sort();
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR"))?);
    fs::write(
        out.join("mobile_assets.rs"),
        format!("const ASSETS:&[(&str,&[u8])]=&[{}];", items.join("\n")),
    )
}
