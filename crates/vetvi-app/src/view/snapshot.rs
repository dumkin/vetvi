//! A detached reader holds a pinned Git object or the exact displayed patch.
//! It has no repository writer, watcher or path-based fallback.
use super::*;
use std::ops::Range;

enum Start {
    Tree {
        root: PathBuf,
        oid: String,
    },
    Patch {
        path: String,
        text: String,
        limited: bool,
    },
}
struct Folder {
    title: String,
    items: Vec<read::TreeEntry>,
    row: usize,
}
struct Document {
    path: String,
    text: String,
    offsets: Vec<usize>,
    patch: bool,
    limited: bool,
}
impl Document {
    fn new(path: String, text: String, patch: bool, limited: bool) -> Self {
        let mut offsets = vec![0];
        offsets.extend(text.match_indices('\n').map(|(at, _)| at + 1).take(500_000));
        let cut = *offsets.last().unwrap_or(&0);
        let limited = limited || offsets.len() > 500_000 && cut < text.len();
        if offsets.len() <= 500_000 && cut != text.len() {
            offsets.push(text.len());
        }
        Self {
            path,
            text,
            offsets,
            patch,
            limited,
        }
    }
    fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }
    fn line(&self, row: usize) -> &str {
        let Some(pair) = self.offsets.get(row..=row + 1) else {
            return "";
        };
        self.text[pair[0]..pair[1]].trim_end_matches(['\r', '\n'])
    }
}
struct Snapshot {
    title: String,
    root: Option<PathBuf>,
    folders: Vec<Folder>,
    document: Option<Document>,
    rows: Vec<usize>,
    filter: Entity<InputState>,
    selection: usize,
    code_row: usize,
    pan: usize,
    list: UniformListScrollHandle,
    code: UniformListScrollHandle,
    generation: u64,
    status: String,
    focus: FocusHandle,
    code_focus: bool,
    spaces: bool,
    tab: usize,
    palette: Paint,
}

impl Vetvi {
    pub(crate) fn browse_revision(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        if id.is_empty() {
            self.message = "Choose a commit first.".into();
            return;
        }
        self.snapshot_window(
            Start::Tree {
                root: self.t.path.clone(),
                oid: id,
            },
            w,
            cx,
        )
    }
    pub(crate) fn detach_diff(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let t = &self.t;
        let (Some(file), Some(p)) = (t.item(), t.patch.as_ref()) else {
            self.message = "Open one text diff first.".into();
            return;
        };
        if !t.viewing || t.reader.continuous.is_some() || t.reader.full.is_some() || p.binary {
            self.message = "Open a single text diff to detach it.".into();
            return;
        }
        let suffix = if self.ignore {
            " · Whitespace changes hidden"
        } else {
            ""
        };
        let path = format!("{}{suffix}", file.path);
        self.snapshot_window(
            Start::Patch {
                path,
                text: p.text.clone(),
                limited: p.truncated || p.invalid_utf8,
            },
            w,
            cx,
        );
    }
    fn snapshot_window(&mut self, start: Start, w: &mut Window, cx: &mut Context<Self>) {
        let label = match &start {
            Start::Tree { oid, .. } => format!("{} · {} · Vetvi", name(&self.t.path), short(oid)),
            Start::Patch { path, .. } => format!("{path} · Diff · Vetvi"),
        };
        let palette = self.paint(w);
        let tab = self.prefs.tab;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1040.), px(720.)),
                cx,
            ))),
            window_min_size: Some(size(px(580.), px(360.))),
            app_id: Some("vetvi".into()),
            #[cfg(target_os = "linux")]
            icon: Some(brand::window_icon()),
            titlebar: Some(TitlebarOptions {
                title: Some(label.into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let opening = gpui_kit::open_window(options, cx, move |w, cx| {
            cx.new(|cx| Snapshot::new(start, palette, tab, w, cx))
        });
        cx.spawn(async move |this, cx| {
            if let Err(err) = opening.await {
                let _ = this.update(cx, |s, cx| {
                    s.message = format!("Could not open the snapshot window. {err}");
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

enum Loaded {
    Folder(Vec<read::TreeEntry>),
    Document(Document),
}
impl Snapshot {
    fn new(
        start: Start,
        palette: Paint,
        tab: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let filter = cx.new(|cx| InputState::new(w, cx).placeholder("Filter this folder"));
        cx.subscribe(&filter, |s, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                s.filter_folder(cx);
            }
        })
        .detach();
        let mut view = Self {
            title: String::new(),
            root: None,
            folders: Vec::new(),
            document: None,
            rows: vec![],
            filter,
            selection: 0,
            code_row: 0,
            pan: 0,
            list: UniformListScrollHandle::new(),
            code: UniformListScrollHandle::new(),
            generation: 0,
            status: String::new(),
            focus,
            code_focus: false,
            spaces: palette.spaces,
            tab,
            palette,
        };
        match start {
            Start::Tree { root, oid } => {
                view.title = format!("Tree · {}", short(&oid));
                view.root = Some(root);
                view.load(
                    read::TreeEntry {
                        name: String::new(),
                        oid,
                        mode: "040000".into(),
                    },
                    cx,
                );
            }
            Start::Patch {
                path,
                text,
                limited,
            } => {
                view.title = "Diff snapshot".into();
                view.code_focus = true;
                view.document = Some(Document::new(path, text, true, limited));
            }
        }
        view
    }
    fn filter_folder(&mut self, cx: &mut Context<Self>) {
        let query = self.filter.read(cx).value().to_lowercase();
        self.rows.clear();
        if let Some(folder) = self.folders.last() {
            self.rows.extend(
                folder
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| query.is_empty() || x.name.to_lowercase().contains(&query))
                    .map(|(i, _)| i),
            );
        }
        self.selection = 0;
        self.list.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }
    fn clear_filter(&self, w: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |f, cx| f.set_value("", w, cx));
    }
    fn activate(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(&row) = self.rows.get(index) else {
            return;
        };
        let Some(folder) = self.folders.last_mut() else {
            return;
        };
        let Some(entry) = folder.items.get(row).cloned() else {
            return;
        };
        folder.row = row;
        self.selection = index;
        self.focus.focus(w, cx);
        self.code_focus = false;
        if entry.folder() {
            self.clear_filter(w, cx);
        }
        self.load(entry, cx);
    }
    fn up(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.folders.len() < 2 {
            return;
        }
        self.generation += 1;
        self.folders.pop();
        self.clear_filter(w, cx);
        self.filter_folder(cx);
        self.selection = self.folders.last().map_or(0, |f| f.row);
        self.list
            .scroll_to_item(self.selection, ScrollStrategy::Nearest);
        self.status.clear();
        self.code_focus = false;
        self.document = None;
        self.focus.focus(w, cx);
        cx.notify();
    }
    fn load(&mut self, entry: read::TreeEntry, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.generation += 1;
        let ticket = self.generation;
        self.document = None;
        self.code_row = 0;
        self.pan = 0;
        self.code = UniformListScrollHandle::new();
        self.status = format!("Loading {}…", entry.name);
        cx.notify();
        let title = entry.name.clone();
        cx.spawn(async move |this, cx| {
            let data = cx
                .background_executor()
                .spawn(async move {
                    if entry.folder() {
                        return read::tree_entries(&root, &entry.oid).map(Loaded::Folder);
                    }
                    if entry.gitlink() {
                        return Ok(Loaded::Document(Document::new(
                            entry.name,
                            format!("Submodule commit {}", entry.oid),
                            false,
                            false,
                        )));
                    }
                    let link = entry.link();
                    let bytes = read::FileVersion::Blob(entry.oid.clone()).read(&root)?;
                    let size = bytes.len();
                    let path = if link {
                        format!("{} · symbolic link target", entry.name)
                    } else {
                        entry.name
                    };
                    let text = String::from_utf8(bytes)
                        .ok()
                        .filter(|t| !t.contains('\0'))
                        .unwrap_or_else(|| {
                            format!("Binary or non-UTF-8 object · {size} bytes\n{}", entry.oid)
                        });
                    Ok(Loaded::Document(Document::new(path, text, false, false)))
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if ticket != s.generation {
                    return;
                }
                s.status.clear();
                match data {
                    Ok(Loaded::Folder(items)) => {
                        s.folders.push(Folder {
                            title,
                            items,
                            row: 0,
                        });
                        s.filter_folder(cx);
                    }
                    Ok(Loaded::Document(doc)) => s.document = Some(doc),
                    Err(err) => s.status = format!("Unable to read this Git object. {err}"),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn copy(&mut self, whole: bool, cx: &mut Context<Self>) {
        if let Some(doc) = &self.document {
            let content = if whole {
                doc.text.clone()
            } else {
                doc.line(self.code_row).to_owned()
            };
            cx.write_to_clipboard(ClipboardItem::new_string(content));
        }
    }
    fn keys(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        let editing = self.filter.read(cx).focus_handle(cx).is_focused(w);
        if editing && !matches!(key, "escape" | "enter" | "down" | "up") {
            return;
        }
        match key {
            "escape" if editing => {
                self.clear_filter(w, cx);
                self.focus.focus(w, cx);
            }
            "escape" => w.remove_window(),
            "f" if (mods.control || mods.platform) && self.root.is_some() => {
                self.filter.update(cx, |f, cx| f.focus(w, cx))
            }
            "c" if mods.control || mods.platform => self.copy(mods.shift, cx),
            "tab" if self.document.is_some() && self.root.is_some() => {
                self.code_focus = !self.code_focus
            }
            "left" if self.code_focus => self.pan = self.pan.saturating_sub(8),
            "right" if self.code_focus => self.pan = self.pan.saturating_add(8),
            "left" | "backspace" if !self.code_focus => self.up(w, cx),
            "right" | "enter" if !self.code_focus || editing => {
                self.activate(self.selection, w, cx)
            }
            "down" | "up" | "pagedown" | "pageup" | "home" | "end" => {
                if editing {
                    self.focus.focus(w, cx);
                    self.code_focus = false;
                }
                let (row, len, scroll) = if self.code_focus {
                    (
                        &mut self.code_row,
                        self.document.as_ref().map_or(0, Document::len),
                        &self.code,
                    )
                } else {
                    (&mut self.selection, self.rows.len(), &self.list)
                };
                let n = if key.starts_with("page") { 16 } else { 1 };
                *row = match key {
                    "home" => 0,
                    "end" => len.saturating_sub(1),
                    "pageup" | "up" => row.saturating_sub(n),
                    _ => row.saturating_add(n).min(len.saturating_sub(1)),
                };
                scroll.scroll_to_item(*row, ScrollStrategy::Nearest);
            }
            _ => return,
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
    fn entries(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let c = self.palette;
        let Some(folder) = self.folders.last() else {
            return vec![];
        };
        range
            .filter_map(|i| {
                let entry = folder.items.get(*self.rows.get(i)?)?;
                let glyph = if entry.folder() {
                    "folder"
                } else if entry.gitlink() {
                    "boxes"
                } else if entry.link() {
                    "link"
                } else {
                    "file"
                };
                let hint = format!("{} · {}", entry.name, entry.oid);
                Some(
                    line()
                        .id(("entry", i))
                        .h(px(28.))
                        .px_2()
                        .gap_2()
                        .cursor_pointer()
                        .role(Role::Button)
                        .aria_label(hint.clone())
                        .aria_selected(i == self.selection)
                        .when(i == self.selection, |v| {
                            v.bg(rgb(if self.code_focus { c.hover } else { c.select }))
                        })
                        .hover(move |v| v.bg(rgb(c.hover)))
                        .child(icon(glyph))
                        .child(txt(entry.name.clone()).flex_1())
                        .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                        .on_click(cx.listener(move |s, _, w, cx| s.activate(i, w, cx))),
                )
            })
            .collect()
    }
    fn lines(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let c = self.palette;
        let Some(doc) = &self.document else {
            return vec![];
        };
        range
            .map(|i| {
                let text = doc.line(i);
                let bg = if self.code_focus && self.code_row == i {
                    c.select
                } else if doc.patch {
                    match text.as_bytes().first() {
                        Some(b'+') => tint(c.bg, c.green, 14),
                        Some(b'-') => tint(c.bg, c.red, 14),
                        Some(b'@') => c.panel,
                        _ => c.bg,
                    }
                } else {
                    c.bg
                };
                let displayed = source::DisplayLine::shown(text, self.pan, self.tab, self.spaces);
                line()
                    .id(("code", i))
                    .role(Role::ListItem)
                    .aria_label(format!(
                        "Line {}  {}",
                        i + 1,
                        text.chars().take(512).collect::<String>()
                    ))
                    .aria_selected(self.code_focus && self.code_row == i)
                    .h(px(22.))
                    .gap_2()
                    .bg(rgb(bg))
                    .child(
                        mono((i + 1).to_string())
                            .w(px(58.))
                            .text_right()
                            .text_color(rgb(c.muted)),
                    )
                    .child(mono(displayed.text).flex_1().text_size(px(13.)))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.code_row = i;
                        s.code_focus = true;
                        s.focus.focus(w, cx);
                        cx.notify();
                    }))
            })
            .collect()
    }
}
impl Render for Snapshot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.palette;
        let folders = self
            .folders
            .iter()
            .skip(1)
            .map(|f| f.title.as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        let path = self
            .document
            .as_ref()
            .map(|d| d.path.as_str())
            .unwrap_or_default();
        let label = [folders.as_str(), path]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join(" / ");
        let chip = |label: &'static str| {
            line()
                .id(label)
                .role(Role::Button)
                .aria_label(label)
                .rounded_md()
                .h(px(26.))
                .px_2()
                .cursor_pointer()
                .text_color(rgb(c.link))
                .hover(move |v| v.bg(rgb(c.hover)))
                .child(label)
        };
        let mut body = line().flex_1().min_h_0().items_start();
        if self.root.is_some() {
            let entries = uniform_list(
                "tree-paths",
                self.rows.len(),
                cx.processor(|s, range, _, cx| s.entries(range, cx)),
            );
            body = body.child(
                col()
                    .w(px(258.))
                    .flex_shrink_0()
                    .h_full()
                    .bg(rgb(c.panel))
                    .child(
                        line()
                            .px_1()
                            .gap_1()
                            .h(px(42.))
                            .when(self.folders.len() > 1, |v| {
                                v.child(chip("Up").on_click(cx.listener(|s, _, w, cx| s.up(w, cx))))
                            })
                            .child(div().flex_1().min_w_0().child(Input::new(&self.filter))),
                    )
                    .child(controls::list_viewport(
                        "snapshot-tree-scroll",
                        entries,
                        &self.list,
                        c,
                    ))
                    .child(
                        txt(format!("{} entries", self.rows.len()))
                            .text_color(rgb(c.muted))
                            .p_2(),
                    ),
            );
        }
        if let Some(doc) = &self.document {
            let lines = uniform_list(
                "snapshot-code",
                doc.len(),
                cx.processor(|s, range, _, cx| s.lines(range, cx)),
            );
            body = body.child(
                col()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .child(controls::list_viewport(
                        "snapshot-scroll",
                        lines,
                        &self.code,
                        c,
                    ))
                    .when(doc.limited, |v| {
                        v.child(
                            txt("Limited preview · some content is unavailable")
                                .text_color(rgb(c.gold))
                                .p_2(),
                        )
                    }),
            );
        } else {
            body = body.child(
                txt(if self.status.is_empty() {
                    "Choose a file to preview its committed contents.".to_owned()
                } else {
                    self.status.clone()
                })
                .id("object-status")
                .role(Role::Status)
                .p_4()
                .text_color(rgb(c.muted)),
            );
        }
        col()
            .size_full()
            .bg(rgb(c.bg))
            .text_color(rgb(c.txt))
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::keys))
            .child(
                line()
                    .h(px(42.))
                    .px_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(c.edge))
                    .child(
                        txt(self.title.clone())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(c.accent)),
                    )
                    .child(txt(label).flex_1())
                    .child(
                        chip("Spaces")
                            .aria_toggled(self.spaces.into())
                            .when(self.spaces, |v| v.bg(rgb(c.select)))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.spaces = !s.spaces;
                                cx.notify();
                            })),
                    )
                    .when(self.document.is_some(), |v| {
                        v.child(
                            chip("Copy all").on_click(cx.listener(|s, _, _, cx| s.copy(true, cx))),
                        )
                    })
                    .child(chip("Close").on_click(|_, w, _| w.remove_window())),
            )
            .child(body)
            .child(
                line()
                    .h(px(30.))
                    .px_2()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(c.edge))
                    .child(txt("Read only").text_color(rgb(c.accent)))
                    .child(
                        txt(if self.code_focus {
                            "← →  Pan     ↑ ↓  Select line     Copy with Ctrl/Cmd+C"
                        } else {
                            "↑ ↓  Select     Enter  Open     ←  Up     Tab  Code"
                        })
                        .text_color(rgb(c.muted)),
                    ),
            )
    }
}
