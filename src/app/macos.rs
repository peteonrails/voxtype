//! macOS first-launch setup. Only compiled when the binary is launched as
//! a `.app` bundle on macOS.

use voxtype::config;

/// First-launch setup for macOS app bundle launches: create the default
/// config when there is none.
///
/// No model is downloaded here, as on Linux. With no model and no cloud
/// engine, the daemon this launch starts posts one notification saying what
/// to run: `voxtype setup first-run --download` for a model, or
/// `voxtype configure` for a cloud engine.
pub(crate) async fn first_launch_setup(_config: &config::Config) {
    let Some(config_path) = config::Config::default_path() else {
        return;
    };
    if config_path.exists() {
        return;
    }
    if let Some(parent) = config_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let content = config::default_config_content();
    if std::fs::write(&config_path, &content).is_ok() {
        tracing::info!("Created default config: {:?}", config_path);
    }
}
