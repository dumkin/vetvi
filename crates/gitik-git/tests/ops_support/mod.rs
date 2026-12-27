use std::path::Path;
use std::process::Command;

/// Re-exec this test in its own clean environment without mutating the test runner.
pub fn isolated(test: Option<&str>) -> bool {
    if std::env::var_os("GITIK_OPS_TEST_CHILD").is_some() {
        return true;
    }
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("gitconfig");
    std::fs::write(&config,"[user]\n\tname = Fixture\n\temail = fixture@example.invalid\n[core]\n\tautocrlf = false\n[init]\n\tdefaultBranch = main\n").unwrap();
    let mut cmd = Command::new(std::env::current_exe().unwrap());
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
        .env("GIT_CONFIG_GLOBAL", config)
        .env("GITIK_OPS_TEST_CHILD", "1")
        .env("XDG_CONFIG_HOME", home.path())
        .env_remove("SSH_AUTH_SOCK")
        .status()
        .unwrap();
    assert!(status.success(), "Isolated test failed: {test:?}");
    false
}

pub fn git(root: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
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
