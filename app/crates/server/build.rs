use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=../../ui/dist-mobile");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
    let dest = out_dir.join("mobile_assets.rs");
    let _ = fs::write(
        dest,
        "/// 编译期内嵌的移动端静态资产表（由 T-P3-001 完整生成）。\npub const EMBEDDED_MOBILE_ASSETS: &[(&str, &str, &[u8])] = &[];\n",
    );
}
