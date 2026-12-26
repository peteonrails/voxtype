//! Download and inspect the optional punctuation/casing cleanup model.

use super::{model, print_info, print_success, print_warning};

fn is_installed(path: &std::path::Path) -> bool {
    path.join(crate::text::punctuation::MODEL_GGUF_NAME)
        .exists()
}

pub fn download_model() -> anyhow::Result<()> {
    let path = model::punctuation_model_path();
    if is_installed(&path) {
        print_success(&format!(
            "Punctuation/casing model already installed: {}",
            path.display()
        ));
        return Ok(());
    }

    println!("Downloading punctuation/casing model (about 290 MB)...");
    model::download_punctuation_model()?;
    print_success("Punctuation/casing model installed.");
    print_info("Enable with: voxtype config set text.punctuation_casing true");
    Ok(())
}

pub fn show_status() {
    let path = model::punctuation_model_path();
    if is_installed(&path) {
        print_success(&format!(
            "Punctuation/casing model installed: {}",
            path.display()
        ));
    } else {
        print_warning("Punctuation/casing model is not installed");
        print_info("Download with: voxtype setup punctuation");
    }
}
