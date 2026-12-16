//! Local foreground models from PR #115. Only the Download button contacts
//! the model host. Tracing and mask cleanup always run on this computer.
use super::*;
use anyhow::{Context, Result, ensure};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use zigzag::matte::{self, Matte, Model};

fn model_path(model: &Model) -> Result<PathBuf> {
    Ok(crate::dock::config_file("models")
        .context("No settings folder")?
        .join(model.file))
}

fn installed(model: &Model) -> bool {
    model_path(model)
        .ok()
        .and_then(|p| p.metadata().ok())
        .is_some_and(|m| m.len() == model.bytes)
}

fn download(model: &Model, stop: &AtomicBool) -> Result<()> {
    use std::process::{Command, Stdio};
    let path = model_path(model)?;
    std::fs::create_dir_all(path.parent().context("No model folder")?)?;
    let part = path.with_extension(format!(
        "{}.{}.part",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    let fetch = || -> Result<()> {
        let mut curl = Command::new(crate::teach::rehearse::program_quiet("curl"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            curl.creation_flags(0x08000000);
        }
        let mut child = curl
            .args([
                "--disable",
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-time",
                "3600",
                "--max-filesize",
                &model.bytes.to_string(),
                "--output",
            ])
            .arg(&part)
            .arg(model.url)
            .stderr(Stdio::piped())
            .spawn()
            .context("curl")?;
        while child.try_wait()?.is_none() {
            if stop.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!(matte::STOPPED);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let out = child.wait_with_output()?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        model.verify(&part)?;
        std::fs::rename(&part, &path)?;
        Ok(())
    };
    let result = fetch();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

// Keep one optimized graph between pictures. Never hold the lock while
// running inference or warming up a new model.
static LOADED: Mutex<Option<(&'static str, Arc<Matte>)>> = Mutex::new(None);

pub(super) fn mask(
    image: &Image,
    model: Option<&'static Model>,
    stop: &AtomicBool,
) -> Result<Option<Vec<u8>>> {
    ensure!(!stop.load(Ordering::Relaxed), matte::STOPPED);
    let Some(model) = model else {
        return foreground::mask(image);
    };
    let cached = {
        let mut cache = LOADED.lock().unwrap_or_else(|e| e.into_inner());
        match cache.as_ref() {
            Some((id, graph)) if *id == model.id => Some(graph.clone()),
            _ => {
                *cache = None;
                None
            }
        }
    };
    let graph = if let Some(graph) = cached {
        graph
    } else {
        let path = model_path(model)?;
        let graph = Arc::new(Matte::load(&path, model).inspect_err(|_| {
            // Only a damaged file is fetched again: any other trouble (too
            // little memory, say) may pass, and the download's a big one.
            if model.verify(&path).is_err_and(|e| !e.is::<std::io::Error>()) {
                let _ = std::fs::remove_file(&path);
            }
        })?);
        ensure!(!stop.load(Ordering::Relaxed), matte::STOPPED);
        *LOADED.lock().unwrap_or_else(|e| e.into_inner()) = Some((model.id, graph.clone()));
        graph
    };
    Ok(Some(graph.mask_unless(image, stop)?))
}

pub(super) struct Models {
    // None uses the existing automatic path, including color-only removal.
    pub choice: Option<&'static Model>,
    // Automatic can mean a different model on the computer reopening the SVG.
    pub restored_method: Option<String>,
    automatic: Option<&'static Model>,
    pub stop: Arc<AtomicBool>,
    missing: bool,
    fetching: Option<Receiver<Result<(), String>>>,
    error: Option<String>,
    saved_masks: Vec<(String, Arc<Foreground>)>,
}

impl Drop for Models {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Models {
    pub fn new(id: Option<&str>) -> Self {
        // Preserve existing rembg installations. Elsewhere the small
        // built-in model works without a Python setup.
        let automatic = if foreground::native()
            || std::env::var_os("PATH").is_some_and(|paths| {
                std::env::split_paths(&paths).any(|p| {
                    p.join(if cfg!(windows) { "rembg.exe" } else { "rembg" })
                        .is_file()
                })
            }) {
            None
        } else {
            Some(matte::DEFAULT)
        };
        let choice = id.and_then(matte::model);
        Self {
            choice,
            automatic,
            restored_method: None,
            stop: Arc::default(),
            missing: choice.or(automatic).is_some_and(|m| !installed(m)),
            fetching: None,
            error: None,
            saved_masks: Vec::new(),
        }
    }

    pub fn active(&self) -> Option<&'static Model> {
        self.choice.or(self.automatic)
    }

    /// Which model would run here. A saved automatic mask may have been
    /// made by a different backend on another computer.
    fn local_method(&self) -> &'static str {
        self.active().map(|m| m.id).unwrap_or_else(|| {
            if foreground::native() { "vision" } else { "rembg" }
        })
    }

    pub(super) fn mask_method(&self) -> &str {
        self.restored_method.as_deref().unwrap_or_else(|| self.local_method())
    }

    pub fn downloading(&self) -> bool {
        self.fetching.is_some()
    }

    pub fn cancel(&mut self, mask: &mut Arc<Foreground>) {
        self.select(self.choice, mask);
    }

    pub fn pending(&self) -> bool {
        self.missing || self.fetching.is_some()
    }

    fn select(&mut self, choice: Option<&'static Model>, mask: &mut Arc<Foreground>) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        self.fetching = None;
        self.error = None;
        if mask.encoded.get().is_some() || matches!(mask.raw.get(), Some(Ok(_))) {
            self.saved_masks.push((self.mask_method().to_owned(), mask.clone()));
        }
        self.restored_method = None;
        self.choice = choice;
        let id = self.local_method();
        *mask = self
            .saved_masks
            .iter()
            .position(|(k, _)| k == id)
            .map(|i| self.saved_masks.swap_remove(i).1)
            .unwrap_or_default();
        self.missing = mask.missing() && self.active().is_some_and(|m| !installed(m));
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.fetching else { return };
        match rx.try_recv() {
            Ok(Ok(())) => self.missing = false,
            Ok(Err(e)) => self.error = Some(e),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(_) => self.error = Some(tr("Try Again").into()),
        }
        self.fetching = None;
    }
}

impl TraceUi {
    pub(super) fn choose_model(&mut self, choice: Option<&'static Model>) {
        self.models.select(choice, &mut self.mask);
        self.cleanup = choice.map(|_| MaskOptions::default());
        self.whole = None;
        self.running = None;
        self.traced = None;
    }

    pub(super) fn model_controls(&mut self, ui: &mut egui::Ui) {
        let mut chosen = self.models.choice;
        theme::form_under(ui, "trace-background-model", 1, |f| {
            f.row(tr("Model"), |ui, l| {
                egui::ComboBox::from_id_salt("background-method")
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(chosen.map_or(tr("Automatic"), |m| m.title))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut chosen, None, tr("Automatic"));
                        for m in matte::MODELS {
                            let mb = crate::library::size_text(m.bytes);
                            ui.selectable_value(
                                &mut chosen,
                                Some(m),
                                format!("{} · {}", m.title, mb),
                            )
                            .on_hover_text(about(m));
                        }
                    })
                    .response
                    .labelled_by(l);
            });
        });
        if chosen != self.models.choice {
            self.choose_model(chosen);
        }
        if !self.finds_subject() {
            return;
        }
        if let Some(m) = self.models.active() {
            if self.models.fetching.is_some() {
                theme::caption(ui, tr!("Downloading {name}…", name = m.title));
                return;
            }
            if self.models.missing && self.mask.missing() {
                if let Some(error) = &self.models.error {
                    theme::caption(
                        ui,
                        tr!("Couldn't remove the background: {error}", error = error),
                    );
                }
                let size = crate::library::size_text(m.bytes);
                if ui
                    .button(format!("{} {} · {}", tr("Download"), m.title, size))
                    .clicked()
                {
                    self.models.error = None;
                    let (tx, rx) = channel();
                    self.models.fetching = Some(rx);
                    let stop = self.models.stop.clone();
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(download(m, &stop).map_err(|e| format!("{e:#}")));
                        ctx.request_repaint();
                    });
                }
                return;
            }
        }
        if let Some(Err(error)) = self.mask.raw.get() {
            theme::caption(
                ui,
                tr!("Couldn't remove the background: {error}", error = error),
            );
            if ui.button(tr("Try Again")).clicked() {
                // (The model's asked for again only if its file went.)
                let cleanup = self.cleanup;
                self.choose_model(chosen);
                self.cleanup = cleanup;
            }
            return;
        }
        self.mask_controls(ui);
    }
}
fn about(m: &zigzag::matte::Model) -> &str {
    match m.id {
        "u2netp" => tr("Tiny and fast; rougher edges."),
        "u2net" => tr("The full U²-Net: smoother edges than U²-Netp."),
        "isnet-general-use" => tr("Sharper edges than U²-Net; slower."),
        "birefnet-lite" => tr("The sharpest edges and fine detail; the slowest."),
        _ => m.about,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_masks_follow_their_producer_across_computers() {
        for alpha in [Some(vec![0, 255]), None] {
            let mut models = Models::new(None);
            models.automatic = Some(matte::DEFAULT);
            models.restored_method = Some("vision".into());
            let mut mask = Arc::new(Foreground::default());
            mask.raw.set(Ok(alpha)).unwrap();
            assert_eq!(models.mask_method(), "vision");
            models.select(Some(matte::DEFAULT), &mut mask);
            assert!(mask.missing());
            assert_eq!(models.mask_method(), matte::DEFAULT.id);
        }
    }

    #[test]
    fn model_changes_cancel_old_work_and_reuse_only_matching_masks() {
        let mut models = Models::new(Some("u2netp"));
        let mut mask = Arc::new(Foreground::default());
        mask.raw.set(Ok(Some(vec![0, 255]))).unwrap();
        let previous = mask.clone();
        let old_stop = models.stop.clone();
        models.select(Some(&matte::ISNET), &mut mask);
        assert!(old_stop.load(Ordering::Relaxed));
        assert!(mask.missing());
        assert!(!models.stop.load(Ordering::Relaxed));
        mask.raw.set(Ok(Some(vec![255, 0]))).unwrap();
        models.select(Some(&matte::U2NETP), &mut mask);
        assert!(Arc::ptr_eq(&mask, &previous));
        assert!(!models.pending());
    }
}
