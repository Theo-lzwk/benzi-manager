use benzi_ipc::generate::{bindings, bindings_path};
use std::{error::Error, fs};

fn main() -> Result<(), Box<dyn Error>> {
    let output = bindings_path();
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(output, bindings()?)?;
    Ok(())
}
