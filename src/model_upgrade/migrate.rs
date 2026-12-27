//! Accept, decline and clean up model upgrade offers.
//!
//! Accepting is a transaction over `config.toml`: the file is snapshotted
//! before anything writes it and restored byte for byte if any later step
//! fails (activation, the restart check, or the restarted daemon not coming
//! up). Downloads and checksum checks run before the snapshot, so a failure
//! there never touches the config at all. The old model's files are kept
//! unless the user explicitly runs `--cleanup`.
//!
//! Side effects go through [`MigrateEnv`], so tests drive every failure path
//! with a fake downloader and daemon, without network or systemd.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use super::{
    contained_model_path, migration_target_language, model_location, Accepted, Decline, Offer,
    UpgradeState, UpgradeStatus,
};
use crate::config::{Config, DictationSource};

/// A failed migrate action: the message to print and the exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrateError {
    pub message: String,
    /// 2 for a command the user can fix (unknown offer id), 1 otherwise.
    pub code: i32,
}

impl MigrateError {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: 2,
        }
    }

    fn failed(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: 1,
        }
    }
}

impl std::fmt::Display for MigrateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for MigrateError {}

/// Where an action reads and writes.
#[derive(Debug, Clone)]
pub struct MigratePaths {
    pub config: PathBuf,
    pub models_dir: PathBuf,
    pub state: PathBuf,
}

/// Every side effect accepting an offer has.
pub trait MigrateEnv {
    /// Download a catalog model into the models directory and verify it
    /// before replacing anything.
    fn download(&mut self, model: &str) -> anyhow::Result<()>;
    /// Verify a catalog model already on disk.
    fn verify(&mut self, model: &str) -> anyhow::Result<()>;
    /// Called once the download is done and before `config.toml` is touched.
    /// From here to the end the transaction must run to completion or roll
    /// back, so a cancel (SIGTERM from a GUI, Ctrl-C) cannot stop it halfway.
    fn begin_commit(&mut self) {}
    /// Whether a daemon this command can restart is running.
    fn daemon_running(&mut self) -> bool;
    /// Refuse while the daemon is recording, transcribing or in a meeting.
    fn ensure_idle(&mut self) -> Result<(), String>;
    /// Switch engine and model in one validated config write.
    fn activate(&mut self, config: &Path, engine: &str, model: &str) -> Result<(), String>;
    /// Switch a specific `[profiles.<name>]` entry's engine and model without
    /// clobbering unrelated profile keys (`vocabulary`, `language`, `streaming`,
    /// `post_process_command`, etc.).
    fn activate_profile(
        &mut self,
        config: &Path,
        profile: &str,
        engine: &str,
        model: &str,
    ) -> Result<(), String> {
        let mut editor = crate::tui::ConfigEditor::load_from_path(config.to_path_buf())
            .map_err(|e| e.to_string())?;
        let table = format!("profiles.{profile}");
        editor.set_string(&table, "engine", engine);
        editor.set_string(&table, "model", model);
        editor.save().map_err(|e| e.to_string())
    }
    /// Optional hook to apply migration context (such as dropping deprecated
    /// `[parakeet] model_type` or preserving `gguf.language`). Default is a no-op
    /// for fake test environments.
    fn finalize_migration_config(
        &mut self,
        _config: &Path,
        _previous_engine: &str,
        _previous_model: &str,
        _target_engine: &str,
        _target_model: &str,
    ) -> Result<(), String> {
        Ok(())
    }
    /// Check the written config is one the daemon can start with.
    fn validate_saved(&mut self, config: &Path) -> Result<(), String>;
    /// Restart the daemon and wait until it is ready again.
    fn restart(&mut self) -> Result<(), String>;
}

/// What a successful accept did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptOutcome {
    pub engine: String,
    pub model: String,
    pub previous_model: String,
    pub downloaded: bool,
    pub restarted: bool,
}

enum ResolvedOffer<'a> {
    Root(&'a Offer),
    Profile {
        profile: &'a str,
        previous_engine: &'a str,
        previous_model: &'a str,
        offer: &'a Offer,
    },
}

fn unknown_offer(status: &UpgradeStatus, id: &str, profile_override: Option<&str>) -> MigrateError {
    if let Some(profile) = profile_override {
        let offers = status
            .profile_offers
            .iter()
            .find(|p| p.profile == profile)
            .map(|p| p.offers.iter().map(|o| o.id.as_str()).collect::<Vec<_>>())
            .unwrap_or_default();
        return if offers.is_empty() {
            MigrateError::usage(format!(
                "Profile '{profile}' has no pending model upgrade offers, so there is no offer '{id}'."
            ))
        } else {
            MigrateError::usage(format!(
                "Unknown offer '{id}'. Offers for profile '{profile}': {}",
                offers.join(", ")
            ))
        };
    }

    let known: Vec<&str> = status
        .offers
        .iter()
        .map(|offer| offer.id.as_str())
        .collect();
    if known.is_empty() && status.profile_offers.is_empty() {
        MigrateError::usage(format!(
            "No model upgrade is offered for {} / {}, so there is no offer '{id}'.",
            status.current.engine, status.current.model
        ))
    } else {
        let mut all: Vec<String> = known.into_iter().map(str::to_string).collect();
        for prof in &status.profile_offers {
            for o in &prof.offers {
                all.push(format!("profile:{}:{}", prof.profile, o.id));
            }
        }
        MigrateError::usage(format!(
            "Unknown offer '{id}'. Offers for {}: {}",
            status.current.model,
            all.join(", ")
        ))
    }
}

/// Look up an offer by id, with a message naming the valid ids.
/// Also accepts `profile:<name>:<id>` for profile-scoped offers.
pub fn find_offer<'a>(status: &'a UpgradeStatus, id: &str) -> Result<&'a Offer, MigrateError> {
    find_offer_for_profile(status, id, None)
}

/// [`find_offer`] scoped to an optional `--profile <name>`.
pub fn find_offer_for_profile<'a>(
    status: &'a UpgradeStatus,
    id: &str,
    profile_override: Option<&str>,
) -> Result<&'a Offer, MigrateError> {
    match resolve_offer(status, id, profile_override)? {
        ResolvedOffer::Root(o) => Ok(o),
        ResolvedOffer::Profile { offer, .. } => Ok(offer),
    }
}

fn resolve_offer<'a>(
    status: &'a UpgradeStatus,
    id: &str,
    profile_override: Option<&str>,
) -> Result<ResolvedOffer<'a>, MigrateError> {
    if let Some(profile) = profile_override {
        if let Some(p) = status.profile_offers.iter().find(|p| p.profile == profile) {
            if let Some(offer) = p.offers.iter().find(|o| o.id == id) {
                return Ok(ResolvedOffer::Profile {
                    profile: &p.profile,
                    previous_engine: &p.current.engine,
                    previous_model: &p.current.model,
                    offer,
                });
            }
        }
        return Err(unknown_offer(status, id, Some(profile)));
    }

    if let Some(rest) = id.strip_prefix("profile:") {
        if let Some((profile, offer_id)) = rest.split_once(':') {
            if let Some(p) = status.profile_offers.iter().find(|p| p.profile == profile) {
                if let Some(offer) = p.offers.iter().find(|o| o.id == offer_id) {
                    return Ok(ResolvedOffer::Profile {
                        profile: &p.profile,
                        previous_engine: &p.current.engine,
                        previous_model: &p.current.model,
                        offer,
                    });
                }
            }
        }
        return Err(unknown_offer(status, id, None));
    }

    status
        .offer(id)
        .map(ResolvedOffer::Root)
        .ok_or_else(|| unknown_offer(status, id, None))
}

/// Restore `config` to exactly `snapshot`. `None` means the file did not
/// exist before, so it is removed. A symlinked config is restored in the
/// file it links to, and the link stays.
fn restore_config(config: &Path, snapshot: &Option<Vec<u8>>) -> std::io::Result<()> {
    use std::io::Write;
    let target = crate::config::resolve_config_file(config)?;
    match snapshot {
        Some(bytes) => {
            let dir = target
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            tmp.write_all(bytes)?;
            if let Ok(metadata) = std::fs::metadata(&target) {
                tmp.as_file().set_permissions(metadata.permissions())?;
            }
            tmp.as_file().sync_all()?;
            tmp.persist(&target)
                .map(|_| ())
                .map_err(|error| error.error)
        }
        None => match std::fs::remove_file(&target) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        },
    }
}

fn unchanged(offer_id: &str) -> String {
    format!(
        "Your config is unchanged and the offer stays available. Retry with: voxtype setup migrate --accept {offer_id}"
    )
}

/// Download (if needed), verify, switch, restart, record. Any failure leaves
/// `config.toml` byte-identical and the offer in place.
pub fn accept(
    env: &mut dyn MigrateEnv,
    paths: &MigratePaths,
    status: &UpgradeStatus,
    offer_id: &str,
) -> Result<AcceptOutcome, MigrateError> {
    accept_for_profile(env, paths, status, offer_id, None)
}

/// [`accept`] with an optional explicit `--profile` target.
pub fn accept_for_profile(
    env: &mut dyn MigrateEnv,
    paths: &MigratePaths,
    status: &UpgradeStatus,
    offer_id: &str,
    profile_name: Option<&str>,
) -> Result<AcceptOutcome, MigrateError> {
    let resolved = resolve_offer(status, offer_id, profile_name)?;
    let (offer, target_profile, prev_engine, prev_model, retry_id) = match resolved {
        ResolvedOffer::Root(o) => (
            o,
            None,
            status.current.engine.as_str(),
            status.current.model.as_str(),
            o.id.clone(),
        ),
        ResolvedOffer::Profile {
            profile,
            previous_engine,
            previous_model,
            offer,
        } => (
            offer,
            Some(profile),
            previous_engine,
            previous_model,
            format!("profile:{profile}:{}", offer.id),
        ),
    };

    let mut downloaded = false;
    let ready = offer.download_bytes == 0 && env.verify(&offer.model).is_ok();
    if !ready {
        env.download(&offer.model).map_err(|error| {
            let error = format!("{error:#}");
            MigrateError::failed(format!(
                "Download of {} failed: {}. A partial download is discarded. {}",
                offer.model,
                error.trim_end_matches('.'),
                unchanged(&retry_id)
            ))
        })?;
        downloaded = true;
    }

    env.begin_commit();
    let was_running = env.daemon_running();
    if was_running {
        env.ensure_idle().map_err(|error| {
            MigrateError::failed(format!(
                "{error} The model is downloaded. {}",
                unchanged(&retry_id)
            ))
        })?;
    }

    let snapshot = match std::fs::read(&paths.config) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(MigrateError::failed(format!(
                "Cannot read {}: {error}. {}",
                paths.config.display(),
                unchanged(&retry_id)
            )))
        }
    };
    let rollback = |reason: String| -> MigrateError {
        match restore_config(&paths.config, &snapshot) {
            Ok(()) => MigrateError::failed(format!("{reason} {}", unchanged(&retry_id))),
            Err(error) => MigrateError::failed(format!(
                "{reason} Restoring {} also failed ({error}); check that file before restarting voxtype.",
                paths.config.display()
            )),
        }
    };

    if let Some(profile) = target_profile {
        env.activate_profile(&paths.config, profile, &offer.engine, &offer.model)
            .map_err(|error| {
                rollback(format!(
                    "Could not switch profile '{profile}' to {}: {error}",
                    offer.model
                ))
            })?;
    } else {
        env.activate(&paths.config, &offer.engine, &offer.model)
            .map_err(|error| rollback(format!("Could not switch to {}: {error}", offer.model)))?;
        env.finalize_migration_config(
            &paths.config,
            prev_engine,
            prev_model,
            &offer.engine,
            &offer.model,
        )
        .map_err(|error| rollback(format!("Could not finalize {}: {error}", offer.model)))?;
    }

    env.validate_saved(&paths.config)
        .map_err(|error| rollback(format!("The new selection is not ready to start: {error}")))?;

    let state_snapshot = std::fs::read(&paths.state).ok();
    if target_profile.is_none() {
        let mut state = UpgradeState::load(&paths.state);
        state.accepted = Some(Accepted {
            id: offer.id.clone(),
            engine: offer.engine.clone(),
            model: offer.model.clone(),
            previous_engine: prev_engine.to_string(),
            previous_model: prev_model.to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            first_success: false,
            cleaned: false,
        });
        if let Err(error) = state.save(&paths.state) {
            tracing::warn!(%error, path = %paths.state.display(), "Could not record the accepted model upgrade");
        }
    }

    if was_running {
        if let Err(error) = env.restart() {
            let error = rollback(format!(
                "voxtype did not start with {}: {error}",
                offer.model
            ));
            restore_state(&paths.state, &state_snapshot);
            return Err(match env.restart() {
                Ok(()) => MigrateError::failed(format!(
                    "{} voxtype is running again with {}.",
                    error.message, prev_model
                )),
                Err(again) => MigrateError::failed(format!(
                    "{} Restarting with {} also failed ({again}); run: systemctl --user restart voxtype",
                    error.message, prev_model
                )),
            });
        }
    }

    Ok(AcceptOutcome {
        engine: offer.engine.clone(),
        model: offer.model.clone(),
        previous_model: prev_model.to_string(),
        downloaded,
        restarted: was_running,
    })
}

/// Put the upgrade state file back exactly as it was before an accept.
fn restore_state(path: &Path, snapshot: &Option<Vec<u8>>) {
    let result = match snapshot {
        Some(bytes) => std::fs::write(path, bytes),
        None => match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
    };
    if let Err(error) = result {
        tracing::warn!(%error, path = %path.display(), "Could not restore the model upgrade state");
    }
}

/// Record "keep current model" for one offer, or every current offer when
/// `offer_id` is `None`. Returns the ids declined.
pub fn decline(
    paths: &MigratePaths,
    status: &UpgradeStatus,
    offer_id: Option<&str>,
) -> Result<Vec<String>, MigrateError> {
    let ids: Vec<String> = match offer_id {
        Some(id) => vec![find_offer(status, id)?.id.clone()],
        None => status.offers.iter().map(|offer| offer.id.clone()).collect(),
    };
    if ids.is_empty() {
        return Ok(ids);
    }
    let mut state = UpgradeState::load(&paths.state);
    let version = env!("CARGO_PKG_VERSION").to_string();
    for id in &ids {
        state
            .declined
            .retain(|decline| !(decline.id == *id && decline.from_model == status.current.model));
        state.declined.push(Decline {
            id: id.clone(),
            from_model: status.current.model.clone(),
            version: version.clone(),
        });
    }
    state.save(&paths.state).map_err(|error| {
        MigrateError::failed(format!(
            "Could not record the decline in {}: {error}",
            paths.state.display()
        ))
    })?;
    Ok(ids)
}

/// Delete old 1.x model files from `models_dir`, strictly enforcing
/// `contained_model_path` + `symlink_metadata`. Never follows symlinks.
pub fn cleanup(
    paths: &MigratePaths,
    status: &UpgradeStatus,
) -> Result<(String, u64), MigrateError> {
    let mut state = UpgradeState::load(&paths.state);
    if let Some(accepted) = state.accepted.as_ref() {
        if accepted.cleaned && status.cleanup.is_none() {
            return Err(MigrateError::failed(format!(
                "{} was already removed.",
                accepted.previous_model
            )));
        }
        if !accepted.cleaned && accepted.model == status.current.model && !accepted.first_success {
            return Err(MigrateError::failed(format!(
                "Keeping {} until voxtype has transcribed successfully with {}. Dictate once, then run this again.",
                accepted.previous_model, accepted.model
            )));
        }
        if accepted.model != status.current.model && status.cleanup.is_none() {
            return Err(MigrateError::failed(format!(
                "The configured model is {}, not the accepted {}. Keeping {}.",
                status.current.model, accepted.model, accepted.previous_model
            )));
        }
    }

    let Some(cleanup) = status.cleanup.as_ref() else {
        if state.accepted.is_none()
            && !super::is_valid_2_0_configured_model(
                &status.current.engine,
                &status.current.model,
                &paths.models_dir,
            )
        {
            return Err(MigrateError::failed(
                "Migrate to a 2.0 GGUF or Whisper model first before cleaning up old model files.",
            ));
        }
        return Err(MigrateError::failed(format!(
            "No old models are left in {}, so there is nothing to remove.",
            paths.models_dir.display()
        )));
    };

    let mut bytes = 0;
    let mut removed_models = Vec::new();
    for name in &cleanup.models {
        if *name == status.current.model {
            continue;
        }
        // Locate candidate path either from the scanned `models_dir_artifacts`
        // or from the legacy ONNX directory table / accepted previous engine.
        let candidate_path = status
            .models_dir_artifacts
            .iter()
            .find(|a| a.name == *name)
            .map(|a| a.path.clone())
            .unwrap_or_else(|| {
                if let Some((eng, _)) = super::LEGACY_ONNX_MODEL_DIRS
                    .iter()
                    .find(|(_, d)| *d == name)
                {
                    model_location(&paths.models_dir, eng, name)
                } else if let Some(accepted) = state.accepted.as_ref() {
                    model_location(&paths.models_dir, &accepted.previous_engine, name)
                } else {
                    paths.models_dir.join(name)
                }
            });

        let path = contained_model_path(&paths.models_dir, &candidate_path)
            .map_err(|error| MigrateError::failed(format!("Not removing {name}: {error}")))?;
        let size = super::disk_usage(&path);
        let removed = if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        removed.map_err(|error| {
            MigrateError::failed(format!("Could not remove {}: {error}", path.display()))
        })?;
        bytes += size;
        removed_models.push(name.clone());
    }

    let model = removed_models.join(", ");
    if let Some(accepted) = state.accepted.as_mut() {
        if accepted.model == status.current.model {
            accepted.cleaned = true;
            if let Err(error) = state.save(&paths.state) {
                tracing::warn!(%error, "Could not record the model cleanup");
            }
        }
    }
    Ok((model, bytes))
}

// ------------------------------------------------------------ real system

/// The real environment: catalog downloads with the same progress output as
/// `voxtype setup --download`, the `config select-model` transaction, and
/// `systemctl --user restart voxtype`.
pub struct SystemEnv {
    pub config: Config,
    pub models_dir: PathBuf,
    /// How long a restarted daemon may take to load its model.
    pub ready_timeout: Duration,
}

impl SystemEnv {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            models_dir: Config::models_dir(),
            ready_timeout: Duration::from_secs(180),
        }
    }

    fn systemctl(args: &[&str]) -> Option<String> {
        let output = std::process::Command::new("systemctl")
            .arg("--user")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }
}

fn preserve_backup_path(models_dir: &Path, filename: &str) -> PathBuf {
    let base = models_dir.join(format!("{filename}.1x-deprecated"));
    if std::fs::symlink_metadata(&base).is_err() {
        return base;
    }
    for n in 1..1000u32 {
        let candidate = models_dir.join(format!("{filename}.1x-deprecated.{n}"));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
    base
}

fn download_whisper_preserving_deprecated(models_dir: &Path, model: &str) -> anyhow::Result<()> {
    let artifact = crate::setup::model::whisper_mirror_file(model)
        .ok_or_else(|| anyhow::anyhow!("'{model}' is not a downloadable Whisper model"))?;
    let dest = models_dir.join(&artifact.file);
    let existing_is_deprecated = std::fs::symlink_metadata(&dest).is_ok()
        && crate::transcribe::native::deprecated_whisper_quant_ftype(&dest).is_some();

    if !existing_is_deprecated {
        std::fs::create_dir_all(models_dir)?;
        return crate::setup::model::download_mirrored_file(&artifact, &dest, model);
    }

    // Never clobber an existing deprecated Whisper checkpoint in place:
    // download & verify to a sibling staging file first, preserve the old
    // file under `.1x-deprecated`, then move the verified 2.0 model into `dest`.
    std::fs::create_dir_all(models_dir)?;
    let staging = models_dir.join(format!(".{}.migrate-tmp", artifact.file));
    if std::fs::symlink_metadata(&staging).is_ok() {
        let _ = std::fs::remove_file(&staging);
    }
    if let Err(err) = crate::setup::model::download_mirrored_file(&artifact, &staging, model) {
        let _ = std::fs::remove_file(&staging);
        return Err(err);
    }
    if let Err(err) = crate::setup::model::validate_download(
        &staging,
        None,
        crate::setup::model::ContentCheck::Ggml,
    ) {
        let _ = std::fs::remove_file(&staging);
        return Err(err);
    }
    if let Some(ftype) = crate::transcribe::native::deprecated_whisper_quant_ftype(&staging) {
        let _ = std::fs::remove_file(&staging);
        anyhow::bail!(
            "downloaded {} still uses deprecated weight type {ftype}",
            artifact.file
        );
    }

    let backup = preserve_backup_path(models_dir, &artifact.file);
    std::fs::rename(&dest, &backup).map_err(|e| {
        let _ = std::fs::remove_file(&staging);
        anyhow::anyhow!(
            "could not preserve deprecated {} at {}: {e}",
            dest.display(),
            backup.display()
        )
    })?;
    if let Err(e) = std::fs::rename(&staging, &dest) {
        let _ = std::fs::rename(&backup, &dest);
        let _ = std::fs::remove_file(&staging);
        anyhow::bail!(
            "could not move verified {} into {}: {e}",
            staging.display(),
            dest.display()
        );
    }
    Ok(())
}

impl MigrateEnv for SystemEnv {
    fn download(&mut self, model: &str) -> anyhow::Result<()> {
        if crate::setup::model::is_valid_model(model) {
            download_whisper_preserving_deprecated(&self.models_dir, model)
        } else {
            crate::setup::model::download_gguf_model(model)
        }
    }

    fn verify(&mut self, model: &str) -> anyhow::Result<()> {
        if crate::setup::model::is_valid_model(model) {
            let filename = crate::transcribe::whisper::get_model_filename(model);
            let path = self.models_dir.join(filename);
            crate::setup::model::validate_download(
                &path,
                None,
                crate::setup::model::ContentCheck::Ggml,
            )?;
            if let Some(ftype) = crate::transcribe::native::deprecated_whisper_quant_ftype(&path) {
                anyhow::bail!(
                    "{} uses deprecated 1.x weight type {ftype} (only F32, F16, and Q8_0 are supported in voxtype 2.0)",
                    path.display()
                );
            }
            return Ok(());
        }
        let entry = crate::setup::model::find_gguf_model(model)
            .ok_or_else(|| anyhow::anyhow!("{model} is not in the catalog"))?;
        crate::setup::model::verify_gguf_model(&self.models_dir.join(entry.name), entry)
    }

    fn begin_commit(&mut self) {
        #[cfg(unix)]
        unsafe {
            libc::signal(libc::SIGTERM, libc::SIG_IGN);
            libc::signal(libc::SIGINT, libc::SIG_IGN);
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
        }
    }

    fn daemon_running(&mut self) -> bool {
        Self::systemctl(&["is-active", "voxtype"]).as_deref() == Some("active")
    }

    fn ensure_idle(&mut self) -> Result<(), String> {
        crate::model_selection::validate_idle_for_restart(&self.config)
    }

    fn activate(&mut self, config: &Path, engine: &str, model: &str) -> Result<(), String> {
        let keep_source = self.config.dictation_source() == DictationSource::Cloud;
        crate::config_set::select_model(config.to_path_buf(), engine, model, None, keep_source)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn finalize_migration_config(
        &mut self,
        config: &Path,
        previous_engine: &str,
        previous_model: &str,
        target_engine: &str,
        target_model: &str,
    ) -> Result<(), String> {
        let mut editor = crate::tui::ConfigEditor::load_from_path(config.to_path_buf())
            .map_err(|e| e.to_string())?;
        let mut changed = false;

        if target_engine == "parakeet" && editor.remove_key("parakeet", "model_type") {
            changed = true;
        }
        if let Some(lang) = migration_target_language(
            previous_engine,
            previous_model,
            target_engine,
            target_model,
            &self.config,
        ) {
            editor.set_string("gguf", "language", &lang);
            changed = true;
        }

        if changed {
            editor.save().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn validate_saved(&mut self, config: &Path) -> Result<(), String> {
        let text = std::fs::read_to_string(config).map_err(|error| error.to_string())?;
        let parsed: Config = toml::from_str(&text).map_err(|error| error.to_string())?;
        if parsed.dictation_source() == DictationSource::Cloud {
            // Validate the local setup even when dictation.source = "cloud" is preserved.
            if let Ok(local) = parsed.for_source(DictationSource::Local) {
                crate::model_selection::validate_config_backend(&local)?;
                crate::model_selection::validate_ready(local.engine.name(), local.model_name())?;
            }
            return crate::model_selection::validate_idle_for_restart(&parsed);
        }
        crate::model_selection::validate_saved_for_restart(config)
    }

    fn restart(&mut self) -> Result<(), String> {
        let started = SystemTime::now();
        let status = std::process::Command::new("systemctl")
            .args(["--user", "restart", "voxtype"])
            .stdin(std::process::Stdio::null())
            .status()
            .map_err(|error| format!("systemctl --user restart voxtype: {error}"))?;
        if !status.success() {
            return Err(format!(
                "systemctl --user restart voxtype exited with {status}"
            ));
        }
        let state_file = self.config.resolve_state_file();
        let deadline = Instant::now() + self.ready_timeout;
        let mut active_since: Option<Instant> = None;
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(500));
            let unit = Self::systemctl(&["is-active", "voxtype"]).unwrap_or_default();
            match unit.as_str() {
                "active" => {}
                "activating" | "reloading" => {
                    active_since = None;
                    continue;
                }
                other => {
                    return Err(format!(
                        "the voxtype service is {other} after the restart; see: journalctl --user -u voxtype -n 50"
                    ))
                }
            }
            let since = *active_since.get_or_insert_with(Instant::now);
            match &state_file {
                Some(path) => {
                    let fresh = std::fs::metadata(path)
                        .and_then(|meta| meta.modified())
                        .is_ok_and(|modified| modified >= started);
                    let idle =
                        std::fs::read_to_string(path).is_ok_and(|state| state.trim() == "idle");
                    if fresh && idle {
                        return Ok(());
                    }
                }
                None if since.elapsed() >= Duration::from_secs(5) => return Ok(()),
                None => {}
            }
        }
        Err(format!(
            "voxtype did not report ready within {}s; see: journalctl --user -u voxtype -n 50",
            self.ready_timeout.as_secs()
        ))
    }
}
