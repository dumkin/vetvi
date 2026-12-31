mod background;
pub use background::test_command;
use std::path::Path;

/// Re-exec this test in its own clean environment without mutating the test runner.
pub fn isolated(test: Option<&str>) -> bool {
    isolated_with_protocol(test, "file")
}

pub fn isolated_with_protocol(test: Option<&str>, protocols: &str) -> bool {
    isolated_with_config(test, protocols, "")
}

pub fn isolated_with_config(test: Option<&str>, protocols: &str, extra_config: &str) -> bool {
    if std::env::var_os("VETVI_OPS_TEST_CHILD").is_some() {
        return true;
    }
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("gitconfig");
    std::fs::write(&config,format!("[user]\n\tname = Fixture\n\temail = fixture@example.invalid\n[core]\n\tautocrlf = false\n[init]\n\tdefaultBranch = main\n{extra_config}")).unwrap();
    let mut cmd = test_command(std::env::current_exe().unwrap());
    if let Some(test) = test {
        // Re-run the specifically requested case, including an opt-in benchmark.
        cmd.args(["--exact", test, "--nocapture", "--include-ignored"]);
    }
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(key);
        }
    }
    let status = cmd
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", config)
        .env("GIT_ALLOW_PROTOCOL", protocols)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("VETVI_OPS_TEST_CHILD", "1")
        .env("XDG_CONFIG_HOME", home.path())
        .env_remove("SSH_AUTH_SOCK")
        .status()
        .unwrap();
    assert!(status.success(), "Isolated test failed: {test:?}");
    false
}

pub fn git(root: &Path, args: &[&str]) -> String {
    let result = test_command("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout)
        .unwrap()
        .trim_end()
        .to_string()
}

pub struct Fixture(tempfile::TempDir);
impl Fixture {
    pub fn new() -> Self {
        let fixture = Self(tempfile::tempdir().unwrap());
        fixture.git(&["init", "-b", "main"]);
        fixture
    }
    pub fn root(&self) -> &Path {
        self.0.path()
    }
    pub fn git(&self, args: &[&str]) -> String {
        git(self.root(), args)
    }
    pub fn commit(&self, path: &str, text: &str, message: &str) {
        std::fs::write(self.root().join(path), text).unwrap();
        self.git(&["add", "--", path]);
        self.git(&["commit", "-m", message]);
    }
}
