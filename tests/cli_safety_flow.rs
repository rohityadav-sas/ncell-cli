use std::{fs, path::PathBuf, process::Command};

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("ncell-cli-safety-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("scripts")).unwrap();
        Self { root }
    }

    fn cli(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ncell"));
        cmd.current_dir(&self.root)
            .stdin(std::process::Stdio::null())
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", &self.root)
            .env("XDG_CACHE_HOME", &self.root)
            .env("XDG_DATA_HOME", &self.root)
            .env("APPDATA", &self.root)
            .env("LOCALAPPDATA", &self.root);
        cmd
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn dry_run_and_non_tty_safety_and_script_execution_work_via_binary() {
    let sb = Sandbox::new();

    // --dry-run JSON works offline for standalone mutations
    let out = sb
        .cli()
        .args(["recharge", "card", "123456789012", "--dry-run", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(parsed["dry_run"], true);
    assert_eq!(parsed["pin_masked"], "********9012");

    // Non-TTY mutation without --yes fails cleanly
    let denied = sb
        .cli()
        .args(["transfer", "send", "9800000001", "50"])
        .output()
        .unwrap();
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("--yes"));

    // Help renders cleanly for all new command groups
    for sub in [
        "sim", "usage", "history", "saapati", "transfer", "gift", "recharge", "rewardz", "centers",
        "roaming", "shake",
    ] {
        let help = sb.cli().args([sub, "--help"]).output().unwrap();
        assert!(help.status.success(), "{sub} --help failed");
    }

    // Script runner can execute new --dry-run commands end-to-end
    let script_path = sb.root.join("dry.ncell");
    fs::write(
        &script_path,
        "sim payg enable --dry-run\nsaapati apply 40 --dry-run\n",
    )
    .unwrap();
    let script_out = sb
        .cli()
        .args(["script", "run", script_path.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(
        script_out.status.success(),
        "{}",
        String::from_utf8_lossy(&script_out.stderr)
    );
    let stdout = String::from_utf8(script_out.stdout).unwrap();
    assert!(stdout.contains("\"action\":\"payg_enable\""));
    assert!(stdout.contains("\"action\":\"apply_loan\""));
}
