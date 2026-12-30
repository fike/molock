// SPDX-License-Identifier: Apache-2.0
#![cfg(unix)]

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

const RELEASE_VERSION: &str = "v0.4.0";
const X86_64_TARGET: &str = "x86_64-unknown-linux-gnu";
const AARCH64_TARGET: &str = "aarch64-unknown-linux-gnu";

struct ReleaseFixture {
    _temp: TempDir,
    release_dir: PathBuf,
    bin_dir: PathBuf,
    dest_dir: PathBuf,
}

impl ReleaseFixture {
    fn new(os_name: &str, arch_name: &str) -> Self {
        let temp = TempDir::new().expect("create temp dir");
        let release_dir = temp.path().join("release");
        let bin_dir = temp.path().join("fake-bin");
        let dest_dir = temp.path().join("install-dest");
        fs::create_dir_all(&release_dir).expect("create release dir");
        fs::create_dir_all(&bin_dir).expect("create fake bin dir");
        fs::create_dir_all(&dest_dir).expect("create dest dir");

        write_fake_uname(&bin_dir, os_name, arch_name);

        let x86_archive = create_target_tarball(temp.path(), &release_dir, X86_64_TARGET);
        let arm_archive = create_target_tarball(temp.path(), &release_dir, AARCH64_TARGET);

        let spdx_name = format!("molock-{RELEASE_VERSION}.spdx.json");
        let cdx_name = format!("molock-{RELEASE_VERSION}.cdx.json");
        fs::write(release_dir.join(&spdx_name), "{}\n").expect("write spdx placeholder");
        fs::write(release_dir.join(&cdx_name), "{}\n").expect("write cdx placeholder");

        write_sha256sums(
            &release_dir,
            &[&arm_archive, &x86_archive, &spdx_name, &cdx_name],
        );

        Self {
            _temp: temp,
            release_dir,
            bin_dir,
            dest_dir,
        }
    }

    fn base_url(&self) -> String {
        format!("file://{}", self.release_dir.display())
    }

    fn path_env(&self) -> OsString {
        let mut path = OsString::from(&self.bin_dir);
        if let Some(existing) = std::env::var_os("PATH") {
            path.push(":");
            path.push(existing);
        }
        path
    }

    fn run_install(&self) -> Output {
        Command::new("sh")
            .arg(install_script_path())
            .arg("--base-url")
            .arg(self.base_url())
            .arg("--version")
            .arg(RELEASE_VERSION)
            .arg("--dir")
            .arg(&self.dest_dir)
            .env("PATH", self.path_env())
            .output()
            .expect("execute install.sh")
    }

    fn run_uninstall(&self) -> Output {
        Command::new("sh")
            .arg(install_script_path())
            .arg("--uninstall")
            .arg("--dir")
            .arg(&self.dest_dir)
            .env("PATH", self.path_env())
            .output()
            .expect("execute install.sh --uninstall")
    }
}

fn install_script_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("install.sh")
}

fn set_executable(path: &Path) {
    let mut perms = fs::metadata(path).expect("read metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("set executable permissions");
}

fn write_fake_uname(bin_dir: &Path, os_name: &str, arch_name: &str) {
    let script = format!(
        "#!/bin/sh\ncase \"${{1:-}}\" in\n  -s) printf '%s\\n' '{os_name}' ;;\n  -m) printf '%s\\n' '{arch_name}' ;;\n  *) exit 1 ;;\nesac\n"
    );
    let uname_path = bin_dir.join("uname");
    fs::write(&uname_path, script).expect("write fake uname");
    set_executable(&uname_path);
}

fn create_target_tarball(work_root: &Path, release_dir: &Path, target: &str) -> String {
    let stage_dir = work_root.join(format!("stage-{target}"));
    fs::create_dir_all(&stage_dir).expect("create stage dir");
    let bin_path = stage_dir.join("molock");
    let content = format!("#!/bin/sh\necho \"molock 0.4.0 ({target})\"\n");
    fs::write(&bin_path, content).expect("write fake molock binary");
    set_executable(&bin_path);

    let archive_name = format!("molock-{RELEASE_VERSION}-{target}.tar.gz");
    let archive_path = release_dir.join(&archive_name);
    let status = Command::new("tar")
        .arg("-czf")
        .arg(&archive_path)
        .arg("-C")
        .arg(&stage_dir)
        .arg("molock")
        .status()
        .expect("create release tarball");
    assert!(status.success(), "tar failed for {target}");
    archive_name
}

fn write_sha256sums(release_dir: &Path, files: &[&str]) {
    let output = Command::new("sha256sum")
        .current_dir(release_dir)
        .arg("--")
        .args(files)
        .output()
        .or_else(|_| {
            Command::new("shasum")
                .current_dir(release_dir)
                .args(["-a", "256", "--"])
                .args(files)
                .output()
        })
        .expect("compute sha256 sums");
    assert!(
        output.status.success(),
        "checksum tool failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::write(release_dir.join("SHA256SUMS"), output.stdout).expect("write SHA256SUMS");
}

#[test]
fn test_install_sh_linux_x86_64_and_uninstall() {
    let fixture = ReleaseFixture::new("Linux", "x86_64");
    let output = fixture.run_install();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(output.status.success(), "stderr: {stderr}");
    assert!(
        stdout.contains("molock-v0.4.0-x86_64-unknown-linux-gnu.tar.gz"),
        "unexpected stdout: {stdout}"
    );
    assert!(
        stdout.contains("Verified SHA-256"),
        "unexpected stdout: {stdout}"
    );

    let installed = fixture.dest_dir.join("molock");
    assert!(installed.is_file(), "expected installed binary");

    let run = Command::new(&installed)
        .arg("--version")
        .output()
        .expect("run installed binary");
    assert!(run.status.success());
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "molock 0.4.0 (x86_64-unknown-linux-gnu)"
    );

    let uninstall = fixture.run_uninstall();
    assert!(
        uninstall.status.success(),
        "uninstall stderr: {}",
        String::from_utf8_lossy(&uninstall.stderr)
    );
    assert!(!installed.exists(), "expected binary to be removed");
}

#[test]
fn test_install_sh_linux_aarch64() {
    let fixture = ReleaseFixture::new("Linux", "aarch64");
    let output = fixture.run_install();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(output.status.success(), "stderr: {stderr}");
    assert!(
        stdout.contains("molock-v0.4.0-aarch64-unknown-linux-gnu.tar.gz"),
        "unexpected stdout: {stdout}"
    );

    let installed = fixture.dest_dir.join("molock");
    let run = Command::new(&installed)
        .arg("--version")
        .output()
        .expect("run installed binary");
    assert!(run.status.success());
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "molock 0.4.0 (aarch64-unknown-linux-gnu)"
    );
}

#[test]
fn test_install_sh_linux_arm64_alias() {
    let fixture = ReleaseFixture::new("Linux", "arm64");
    let output = fixture.run_install();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(output.status.success(), "stderr: {stderr}");
    assert!(
        stdout.contains("molock-v0.4.0-aarch64-unknown-linux-gnu.tar.gz"),
        "unexpected stdout: {stdout}"
    );
}

#[test]
fn test_install_sh_rejects_tampered_aarch64_archive() {
    let fixture = ReleaseFixture::new("Linux", "aarch64");
    let archive_path = fixture
        .release_dir
        .join(format!("molock-{RELEASE_VERSION}-{AARCH64_TARGET}.tar.gz"));
    fs::write(&archive_path, b"tampered-archive-bytes").expect("tamper archive");

    let output = fixture.run_install();
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "expected failure on tampered archive"
    );
    assert!(
        stderr.contains("SHA-256 verification failed"),
        "unexpected stderr: {stderr}"
    );
    assert!(
        !fixture.dest_dir.join("molock").exists(),
        "tampered binary must not be installed"
    );
}

#[test]
fn test_install_sh_rejects_unsupported_platform() {
    let fixture = ReleaseFixture::new("Darwin", "arm64");
    let output = fixture.run_install();
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(!output.status.success(), "expected failure on Darwin/arm64");
    assert!(
        stderr.contains(X86_64_TARGET),
        "unexpected stderr: {stderr}"
    );
    assert!(
        stderr.contains(AARCH64_TARGET),
        "unexpected stderr: {stderr}"
    );
    assert!(
        stderr.contains("Darwin/arm64"),
        "unexpected stderr: {stderr}"
    );
}
