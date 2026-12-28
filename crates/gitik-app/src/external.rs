//! Explicit, profile-scoped applications only. Repository configuration and
//! filenames are never interpreted as commands, switches or shell fragments.
use super::*;
use anyhow::ensure;
use std::process::{Command, Stdio};

const EDITOR: &str = "tools/editor";
const TERMINAL: &str = "tools/terminal";

#[derive(Clone)]
pub struct Target {
    pub root: PathBuf,
    pub key: String,
    pub path: PathBuf,
    pub version: read::FileVersion,
    pub line: usize,
    pub copy: bool,
}

impl Target {
    pub fn verify(&self) -> Result<()> {
        profile::verified(&self.root, &self.key)?;
        Ok(())
    }
    pub fn content(&self) -> Result<Vec<u8>> {
        self.verify()?;
        self.version.read(&self.root)
    }
    fn snapshot(&self) -> Result<(tempfile::TempDir, PathBuf)> {
        let bytes = self.content()?;
        ensure!(
            !bytes.contains(&0),
            "Binary files cannot be opened as text."
        );
        let dir = tempfile::Builder::new()
            .prefix("gitik-preview-")
            .tempdir()?;
        let mut file = dir.path().join("source.txt");
        if let Some(ext) = self.path.extension().and_then(|v| v.to_str())
            && ext.len() <= 24
            && ext.chars().all(|v| v.is_ascii_alphanumeric())
        {
            file.set_extension(ext);
        }
        std::fs::write(&file, bytes)?;
        let mut permissions = std::fs::metadata(&file)?.permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions)?;
        Ok((dir, file))
    }
}
impl Tab {
    pub fn source_root(&self) -> (&Path, &str) {
        self.linked
            .as_ref()
            .map_or((&self.path, &self.key), |p| (&p.work.root, &p.work.key))
    }
    pub fn source_position(&self, split: bool) -> (bool, usize) {
        if let Some(view) = &self.reader.full {
            return (view.old, self.cursor + 1);
        }
        let line = self
            .diff
            .row(split, self.cursor, self.right)
            .filter(|_| self.viewing);
        let deleted = self.item().is_some_and(|i| i.status == 'D');
        let old = deleted
            || line.is_some_and(|l| l.old.is_some() && (l.new.is_none() || (split && !self.right)));
        (
            old,
            line.and_then(|l| if old { l.old } else { l.new })
                .unwrap_or(1),
        )
    }
    pub fn target_file(&self, split: bool) -> Result<Target> {
        let (root, key) = self.source_root();
        let item = self.item().context("Choose a file first.")?;
        let (old, line) = self.source_position(split);
        let file = self
            .file_path()
            .context("This file path cannot be opened.")?;
        let change = if self.viewing {
            self.patch_file.as_ref()
        } else {
            self.comparison
                .as_ref()
                .and_then(|c| c.files.get(item.index))
        };
        let version = if let Some(change) = change {
            read::FileVersion::side(change, old)?
        } else {
            ensure!(
                self.working || self.linked.is_some(),
                "Wait for the patch to load."
            );
            ensure!(!old, "Open the diff first to select a deleted file.");
            read::FileVersion::Disk(file.clone())
        };
        let copy = self.linked.is_some() || !matches!(version, read::FileVersion::Disk(_));
        Ok(Target {
            root: root.into(),
            key: key.into(),
            path: file,
            version,
            line,
            copy,
        })
    }
}

fn application(path: &Path) -> Result<Command> {
    ensure!(path.is_absolute(), "Choose an absolute application path.");
    #[cfg(windows)]
    ensure!(
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe")),
        "Select the .exe application directly."
    );
    #[cfg(target_os = "macos")]
    if path.is_dir() && path.extension().is_some_and(|e| e == "app") {
        let mut cmd = Command::new("/usr/bin/open");
        cmd.arg("-a").arg(path);
        return Ok(cmd);
    }
    ensure!(
        path.is_file(),
        "The configured application is missing. Choose it in Settings."
    );
    Ok(Command::new(path))
}
fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn editor_args(cmd: &mut Command, exe: &Path, file: &Path, line: usize) {
    match stem(exe).as_str() {
        "code" | "code-insiders" | "codium" | "cursor" | "subl" | "zed" => {
            if !matches!(stem(exe).as_str(), "subl" | "zed") {
                cmd.arg("--goto");
            }
            let mut at = file.as_os_str().to_owned();
            at.push(format!(":{line}:1"));
            cmd.arg(at);
        }
        "notepad++" => {
            cmd.arg(format!("-n{line}")).arg(file);
        }
        "idea" | "idea64" | "rustrover" | "rustrover64" | "pycharm" | "goland" | "webstorm" => {
            cmd.arg("--line").arg(line.to_string()).arg(file);
        }
        "gvim" | "vim" | "nvim" | "emacs" => {
            cmd.arg(format!("+{line}")).arg(file);
        }
        _ => {
            cmd.arg(file);
        }
    }
}
fn terminal_args(cmd: &mut Command, exe: &Path, dir: &Path) {
    match stem(exe).as_str() {
        "wt" | "windowsterminal" => {
            cmd.arg("-d").arg(".");
        }
        "gnome-terminal" | "xfce4-terminal" | "kitty" | "alacritty" | "foot" => {
            cmd.arg("--working-directory").arg(dir);
        }
        "konsole" => {
            cmd.arg("--workdir").arg(dir);
        }
        "wezterm" => {
            cmd.args(["start", "--cwd"]).arg(dir);
        }
        _ if cfg!(target_os = "macos") && exe.is_dir() => {
            cmd.arg(dir);
        }
        _ => {}
    }
}
fn launch(mut cmd: Command, dir: &Path) -> Result<()> {
    cmd.current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
impl Gitik {
    pub fn choose_tool(&mut self, editor: bool, run: bool, w: &Window, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            directories: cfg!(target_os = "macos"),
            files: true,
            multiple: false,
            prompt: Some(
                if editor {
                    "Choose text editor"
                } else {
                    "Choose terminal application"
                }
                .into(),
            ),
        });
        let generation = (self.seq, self.review_seq, self.patch_seq);
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picker.await
                && let Some(exe) = paths.first()
            {
                let _ = this.update_in(cx, |s, w, cx| {
                    if let Err(e) = application(exe) {
                        s.message = e.to_string();
                    } else if let Some(path) = exe.to_str() {
                        s.save(if editor { EDITOR } else { TERMINAL }, path);
                        if run && generation == (s.seq, s.review_seq, s.patch_seq) {
                            s.external(
                                if editor {
                                    "Open in editor"
                                } else {
                                    "Terminal here"
                                },
                                w,
                                cx,
                            );
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    pub fn external(&mut self, title: &str, w: &Window, cx: &mut Context<Self>) {
        let terminal = title == "Terminal here";
        let reveal = title == "Reveal in folder";
        let (root, key) = self.t.source_root();
        if !self.db.trusted(root, key) || self.preview {
            self.message = "Wait for repository verification before opening tools.".into();
            return;
        }
        let root = root.to_owned();
        let key = key.to_owned();
        let exe = PathBuf::from(self.db.get(if terminal { TERMINAL } else { EDITOR }));
        let target = if terminal || reveal && !matches!(self.t.focus, Focus::Files | Focus::Diff) {
            None
        } else {
            match self.t.target_file(self.split) {
                Ok(t) => Some(t),
                Err(e) if !reveal => {
                    self.message = e.to_string();
                    return;
                }
                Err(_) => None,
            }
        };
        if !reveal && exe.as_os_str().is_empty() {
            self.choose_tool(!terminal, true, w, cx);
            return;
        }
        let work = move || -> Result<(Option<PathBuf>, Option<tempfile::TempDir>)> {
            let loc = read::locate(&root)?;
            ensure!(
                profile::identity(&loc)? == key,
                "Repository changed. Verify trust again."
            );
            if reveal {
                let file = target
                    .and_then(|t| read::regular_path(&root, &t.path).ok())
                    .unwrap_or(root);
                return Ok((Some(file), None));
            }
            let mut cmd = application(&exe)?;
            if let Some(target) = target {
                let (dir, file) = if target.copy {
                    let (dir, path) = target.snapshot()?;
                    (Some(dir), path)
                } else {
                    (None, read::regular_path(&root, &target.path)?)
                };
                editor_args(&mut cmd, &exe, &file, target.line);
                launch(cmd, file.parent().unwrap_or(&root))?;
                Ok((None, dir))
            } else {
                terminal_args(&mut cmd, &exe, &root);
                launch(cmd, &root)?;
                Ok((None, None))
            }
        };
        // The editor can finish launching after the active tab changes.
        // Keep the snapshot alive for the application, not the tab.
        let task = cx.background_spawn(async move { work() });
        cx.spawn_in(w, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |s, cx| {
                match r {
                    Ok((Some(path), _)) => cx.reveal_path(&path),
                    Ok((_, Some(dir))) => {
                        s.snapshots.push_back(dir);
                        if s.snapshots.len() > 32 {
                            s.snapshots.pop_front();
                        }
                    }
                    Ok(_) => {}
                    Err(e) => s.message = format!("Cannot open external tool: {e:#}"),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
#[cfg(test)]
mod tests {
    use super::{Command, Path, editor_args};
    #[test]
    fn literal_paths_and_line_numbers_are_single_arguments() {
        let mut cmd = Command::new("Code.exe");
        editor_args(
            &mut cmd,
            Path::new("Code.exe"),
            Path::new("folder with spaces/$(&foo).rs"),
            123,
        );
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            ["--goto", "folder with spaces/$(&foo).rs:123:1"]
        );
    }
}
