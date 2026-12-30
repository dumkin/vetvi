use super::{Context, ErrorContext, Path, Result, Vetvi, Window, read, short};
use std::io::Write;

impl Vetvi {
    pub(super) fn export_commit_patch(&self, oid: String, w: &Window, cx: &mut Context<Self>) {
        if self.preview {
            return;
        }
        let root = self.t.path.clone();
        let key = self.t.key.clone();
        let dialog = cx.prompt_for_new_path(&root, Some(&format!("{}.patch", short(&oid))));
        cx.spawn_in(w, async move |this, cx| {
            let Ok(result) = dialog.await else { return };
            let _ = this.update_in(cx, |s, w, cx| {
                if s.t.key != key || s.preview {
                    return;
                }
                match result {
                    Ok(Some(path)) => {
                        s.message = format!("Saving patch for {}…", short(&oid));
                        s.worker(
                            w,
                            cx,
                            move || {
                                let bytes = read::commit_patch(&root, &oid)?;
                                save_new(&path, &bytes)?;
                                Ok(path)
                            },
                            |s, result, _, _| {
                                s.message = match result {
                                    Ok(path) => format!("Saved patch to {}", path.display()),
                                    Err(e) => format!("Could not save patch: {e}"),
                                };
                            },
                        );
                    }
                    Ok(None) => return,
                    Err(e) => s.message = format!("Could not choose a file: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

// A failed or canceled export must never leave a plausible partial patch
// behind. Commit the temporary file only if the destination is still free.
fn save_new(path: &Path, patch: &[u8]) -> Result<()> {
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing destination folder")?)?;
    file.write_all(patch)?;
    file.as_file_mut().sync_all()?;
    file.persist_noclobber(path)
        .map_err(|e| match e.error.kind() {
            std::io::ErrorKind::AlreadyExists => {
                anyhow::anyhow!("Choose a new file name. The existing file was left untouched.")
            }
            _ => e.error.into(),
        })?;
    Ok(())
}

#[test]
fn patch_destination_is_never_silently_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let patch = dir.path().join("changes.patch");
    save_new(&patch, b"first").unwrap();
    assert!(save_new(&patch, b"second").is_err());
    assert_eq!(std::fs::read(&patch).unwrap(), b"first");
    assert_eq!(dir.path().read_dir().unwrap().count(), 1);
}
