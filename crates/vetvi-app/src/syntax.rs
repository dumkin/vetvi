//! Highlight patch bodies without loading blobs or consulting the user's filesystem.
//! Each side advances only through the lines that exist in that version.
use super::*;
use crate::source::body;
use std::sync::{
    LazyLock,
    atomic::{AtomicBool, Ordering},
};
use two_face::{
    re_exports::syntect::{
        highlighting::{Color, HighlightState, Highlighter, RangedHighlightIterator, Theme},
        parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet},
    },
    theme::EmbeddedThemeName,
};

static LANGUAGES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
static THEMES: LazyLock<[Theme; 2]> = LazyLock::new(|| {
    let themes = two_face::theme::extra();
    [
        themes[EmbeddedThemeName::OneHalfDark].clone(),
        themes[EmbeddedThemeName::Github].clone(),
    ]
});

// Minified files and machine-generated patches should remain easy to browse.
const MAX_LINE: usize = 8192;
const MAX_ROWS: usize = 32_768;
const MAX_SPANS: usize = 200_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub end: u32,
    pub dark: u32,
    pub light: u32,
}

#[derive(Default)]
pub struct Ink {
    pub language: String,
    pub partial: bool,
    // Most unchanged lines share styles. Keep a separate old version only
    // when the two parsers disagree (e.g. one side opens a block comment).
    rows: Vec<Vec<Span>>,
    old: HashMap<usize, Vec<Span>>,
}
impl Ink {
    pub fn spans(&self, index: usize, old: bool) -> &[Span] {
        if old && let Some(row) = self.old.get(&index) {
            return row;
        }
        self.rows.get(index).map(Vec::as_slice).unwrap_or_default()
    }
}

fn detect(path: &str, first: Option<&str>) -> &'static SyntaxReference {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let lowercase = name.to_ascii_lowercase();
    let ext = lowercase.rsplit_once('.').map(|(_, s)| s).unwrap_or("");
    let alias = match lowercase.as_str() {
        "cargo.lock" | "poetry.lock" | "uv.lock" | "pdm.lock" | "gopkg.lock" => "toml",
        "dockerfile" | "containerfile" => "dockerfile",
        "cmakelists.txt" => "cmake",
        "nginx.conf" => "nginx",
        "justfile" | "makefile" | "gnumakefile" => "makefile",
        "go.mod" | "go.work" => "go",
        "tsconfig.json" | ".eslintrc" | ".prettierrc" | "composer.lock" | ".babelrc" => "json",
        ".env" => "dotenv",
        n if n.starts_with(".env.") => "dotenv",
        n if n.starts_with("dockerfile.")
            || n.ends_with(".dockerfile")
            || n.starts_with("containerfile.") =>
        {
            "dockerfile"
        }
        _ => match ext {
            "mts" | "cts" => "ts",
            "mjs" | "cjs" => "js",
            "tfvars" | "hcl" => "tf",
            "csproj" | "fsproj" | "plist" | "svg" | "xaml" | "props" | "resx" | "targets"
            | "pom" => "xml",
            "jsonc" | "jsonl" | "geojson" | "ipynb" => "json",
            "psm1" | "psd1" => "ps1",
            "zsh" | "bash" | "bats" => "sh",
            "cfg" | "properties" => "ini",
            "mdx" => "md",
            _ => "",
        },
    };
    let by_name = |key: &str| {
        (!key.is_empty())
            .then(|| LANGUAGES.find_syntax_by_token(key))
            .flatten()
    };
    by_name(alias)
        .or_else(|| LANGUAGES.find_syntax_by_extension(name))
        .or_else(|| {
            (!ext.is_empty())
                .then(|| LANGUAGES.find_syntax_by_extension(ext))
                .flatten()
        })
        .or_else(|| {
            first
                .filter(|s| s.len() <= 512)
                .and_then(|line| LANGUAGES.find_syntax_by_first_line(line))
        })
        .unwrap_or_else(|| LANGUAGES.find_syntax_plain_text())
}
fn rgb24(c: Color) -> u32 {
    u32::from_be_bytes([0, c.r, c.g, c.b])
}

struct Parser {
    parse: ParseState,
    states: [HighlightState; 2],
}
impl Parser {
    fn new(language: &SyntaxReference, themes: &[Highlighter; 2]) -> Self {
        Self {
            parse: ParseState::new(language),
            states: std::array::from_fn(|i| HighlightState::new(&themes[i], ScopeStack::new())),
        }
    }
    fn line(&mut self, text: &str, themes: &[Highlighter; 2]) -> Option<Vec<Span>> {
        let mut line = String::with_capacity(text.len() + 1);
        line.push_str(text);
        line.push('\n');
        let changes = self.parse.parse_line(&line, &LANGUAGES).ok()?;
        let [a, b] = &mut self.states;
        let dark = RangedHighlightIterator::new(a, &changes, &line, &themes[0]);
        let light = RangedHighlightIterator::new(b, &changes, &line, &themes[1]);
        let mut spans: Vec<Span> = Vec::new();
        for ((d, _, r), (l, _, _)) in dark.zip(light) {
            let end = r.end.min(text.len()) as u32;
            if end as usize <= r.start {
                continue;
            }
            let dark = rgb24(d.foreground);
            let light = rgb24(l.foreground);
            if let Some(prev) = spans.last_mut()
                && prev.dark == dark
                && prev.light == light
            {
                prev.end = end;
            } else {
                spans.push(Span { end, dark, light });
            }
        }
        Some(spans)
    }
}

fn colorize(
    diff: &Diff,
    path: &str,
    old_path: Option<&str>,
    forced: Option<&str>,
    cancel: &AtomicBool,
) -> Ink {
    let rows = diff.lines.iter().map(|line| Code {
        old: line.old,
        new: line.new,
        kind: line.kind,
        text: body(line),
    });
    colorize_rows(rows, path, old_path, forced, cancel)
}

pub fn hosted(file: &vetvi_forge::File, cancel: &AtomicBool) -> Ink {
    let rows = file.lines.iter().map(|line| Code {
        old: line.old.map(|n| n as usize),
        new: line.new.map(|n| n as usize),
        kind: line.sign,
        text: &line.text,
    });
    colorize_rows(rows, &file.path, file.previous.as_deref(), None, cancel)
}

struct Code<'a> {
    old: Option<usize>,
    new: Option<usize>,
    kind: char,
    text: &'a str,
}

fn colorize_rows<'a>(
    lines: impl Iterator<Item = Code<'a>> + Clone,
    path: &str,
    old_path: Option<&str>,
    forced: Option<&str>,
    cancel: &AtomicBool,
) -> Ink {
    let syntax = |path, old| {
        let first = lines
            .clone()
            .take(256)
            .find(|l| {
                if old {
                    l.old == Some(1)
                } else {
                    l.new == Some(1)
                }
            })
            .map(|l| l.text);
        forced
            .and_then(|s| LANGUAGES.find_syntax_by_name(s))
            .unwrap_or_else(|| detect(path, first))
    };
    let languages = [syntax(old_path.unwrap_or(path), true), syntax(path, false)];
    let mut ink = Ink {
        language: languages[1].name.clone(),
        ..Default::default()
    };
    if languages.iter().all(|s| s.name == "Plain Text") {
        return ink;
    }
    let themes = [Highlighter::new(&THEMES[0]), Highlighter::new(&THEMES[1])];
    let mut parsers: [Option<Parser>; 2] = [None, None];
    let mut count = 0;
    for (i, line) in lines.enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if i >= MAX_ROWS || count >= MAX_SPANS {
            ink.partial = true;
            break;
        }
        if line.kind == '@' {
            parsers = [None, None];
            ink.rows.push(vec![]);
            continue;
        }
        let text = line.text;
        let mut parse = |side: usize| {
            if text.len() <= MAX_LINE
                && let Some(tokens) = parsers[side]
                    .get_or_insert_with(|| Parser::new(languages[side], &themes))
                    .line(text, &themes)
            {
                return tokens;
            }
            parsers[side] = None;
            ink.partial = true;
            vec![]
        };
        let old = line.old.map(|_| parse(0));
        let new = line.new.map(|_| parse(1));
        if let (Some(a), Some(b)) = (&old, &new)
            && a != b
        {
            count += a.len();
            ink.old.insert(i, a.clone());
        }
        let tokens = new.or(old).unwrap_or_default();
        count += tokens.len();
        ink.rows.push(tokens);
    }
    ink
}

#[derive(Default)]
pub struct Syntax {
    pub ink: Ink,
    pub forced: Option<String>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Syntax {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl Vetvi {
    pub fn highlight_patch(&mut self, w: &Window, cx: &mut Context<Self>) {
        let Some(file) = &self.t.patch_file else {
            return;
        };
        let path = file.path.clone();
        let old = file.original_path.clone();
        let forced = self.t.syntax.forced.clone();
        self.t.syntax = Syntax::default();
        self.t.syntax.forced = forced.clone();
        if !self.prefs.syntax || self.t.diff.lines.is_empty() {
            return;
        }
        let cancel = self.t.syntax.cancel.clone();
        let diff = self.t.diff.clone();
        let guard = cancel.clone();
        self.worker(
            w,
            cx,
            move || {
                Ok(colorize(
                    &diff,
                    &path,
                    old.as_deref(),
                    forced.as_deref(),
                    &cancel,
                ))
            },
            move |s, result, _, _| {
                if Arc::ptr_eq(&s.t.syntax.cancel, &guard)
                    && let Ok(ink) = result
                {
                    s.t.syntax.ink = ink;
                }
            },
        );
    }
    pub fn choose_language(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut choices = vec![
            ("Auto-detect from file".into(), Action::Syntax(None)),
            (
                "Plain Text".into(),
                Action::Syntax(Some("Plain Text".into())),
            ),
        ];
        let mut names: Vec<_> = LANGUAGES
            .syntaxes()
            .iter()
            .map(|s| s.name.clone())
            .collect();
        names.sort_unstable();
        names.dedup();
        choices.extend(
            names
                .into_iter()
                .filter(|s| s != "Plain Text")
                .map(|s| (s.clone(), Action::Syntax(Some(s)))),
        );
        self.context_menu("Syntax highlighting", choices, w, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{AtomicBool, Diff, LANGUAGES, body, colorize, detect};

    #[test]
    fn detects_source_and_configuration_formats() {
        for path in [
            "test.RS",
            "api.go",
            "x.py",
            "a.sh",
            "src/a.ts",
            "view.tsx",
            "view.jsx",
            "view.svelte",
            "config.toml",
            "Cargo.lock",
            "app.yml",
            "test.json",
            "app.tf",
            "Dockerfile.prod",
            "app.ps1",
            "file.cs",
            "appdata.xml",
            "icon.svg",
            ".gitignore",
            "app.cpp",
            "app.kt",
            "app.sql",
            "a.css",
            "build.gradle",
            "README.md",
            "nginx.conf",
        ] {
            assert_ne!(detect(path, None).name, "Plain Text", "{path}");
        }
        assert_ne!(
            detect("script", Some("#!/usr/bin/env python3")).name,
            "Plain Text"
        );
        assert_eq!(detect("data.unrecognized", None).name, "Plain Text");
        let names: std::collections::HashSet<_> =
            LANGUAGES.syntaxes().iter().map(|lang| &lang.name).collect();
        assert!(names.len() > 100);
    }

    #[test]
    fn oversized_lines_do_not_disable_later_highlighting_and_overrides_work() {
        let d = Diff::parse(&format!(
            "@@ -0,0 +1,2 @@\n+{}\n+fn foo() {{}}\n",
            "x".repeat(super::MAX_LINE + 1)
        ));
        let run =
            |path, forced, stopped| colorize(&d, path, None, forced, &AtomicBool::new(stopped));
        let ink = run("unknown", Some("Rust"), false);
        assert_eq!(ink.language, "Rust");
        assert!(ink.partial);
        assert!(ink.spans(1, false).is_empty());
        assert!(ink.spans(2, false).len() > 1);
        assert!(run("file.rs", Some("Plain Text"), false).rows.is_empty());
        assert!(run("file.rs", None, true).rows.is_empty());
    }
    #[test]
    fn applies_both_themes_without_crossing_versions_or_hunks() {
        let diff = Diff::parse(
            "@@ -1,2 +1,2 @@\n-/*\n+let n = 3;\n fn example() {}\n@@ -17 +17 @@\n fn example() {}\n",
        );
        let ink = colorize(&diff, "a.rs", None, None, &AtomicBool::new(false));
        assert!(ink.spans(2, false).len() > 1);
        assert_ne!(ink.spans(3, true), ink.spans(3, false));
        assert_eq!(ink.spans(5, true), ink.spans(5, false));
        assert_eq!(ink.spans(5, false), ink.spans(3, false));
        let xml = Diff::parse("@@ -0,0 +1 @@\n+<image id=\"label-Ω\">text</image>");
        let ink = colorize(&xml, "package.xml", None, None, &AtomicBool::new(false));
        let spans = ink.spans(1, false);
        assert!(spans.len() > 4);
        assert!(
            spans
                .windows(2)
                .any(|p| p[0].dark != p[1].dark && p[0].light != p[1].light)
        );
        assert_eq!(
            spans.last().unwrap().end as usize,
            body(&xml.lines[1]).len()
        );
    }
}
