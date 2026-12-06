use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{self, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

pub const ENABLED: bool = option_env!("POPIT_UPDATE").is_some();
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_URL: &str = "https://api.github.com/repos/NickoGNS/popit/releases?per_page=30";
const DOWNLOAD_PREFIX: &str = "https://github.com/NickoGNS/popit/releases/download/";
const EXE_ASSET: &str = "popit.exe";
const SHA_ASSET: &str = "popit.exe.sha256";
const OLD_EXE: &str = "popit.old.exe";
const NEW_EXE: &str = "popit.new.exe";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const GOOD_START_AFTER: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    pub exe_url: String,
    pub sha_url: String,
}

#[derive(Deserialize)]
struct RawRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Deserialize)]
struct RawAsset {
    name: String,
    browser_download_url: String,
}

pub fn newest(json: &str, prerelease: bool, current: &Version) -> Result<Option<Release>, String> {
    let raw: Vec<RawRelease> = serde_json::from_str(json).map_err(|e| format!("bad reply: {e}"))?;
    let asset = |r: &RawRelease, name: &str| {
        r.assets
            .iter()
            .find(|a| a.name == name && a.browser_download_url.starts_with(DOWNLOAD_PREFIX))
            .map(|a| a.browser_download_url.clone())
    };
    Ok(raw
        .iter()
        .filter(|r| !r.draft && (prerelease || !r.prerelease))
        .filter_map(|r| {
            let version = Version::parse(r.tag_name.trim_start_matches('v')).ok()?;
            if (!prerelease && !version.pre.is_empty()) || version <= *current {
                return None;
            }
            Some(Release {
                version,
                exe_url: asset(r, EXE_ASSET)?,
                sha_url: asset(r, SHA_ASSET)?,
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version)))
}

pub fn check_blocking(prerelease: bool) -> Result<Option<Release>, String> {
    let current = Version::parse(VERSION).map_err(|e| e.to_string())?;
    let body = fetch(RELEASES_URL)?;
    newest(&String::from_utf8_lossy(&body), prerelease, &current)
}

/// Windows ships curl.exe (10 1803+): no HTTP client in Popit. Called by full path so a
/// look-alike earlier on PATH is never run.
fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let out = Command::new(crate::win::system_file(r"System32\curl.exe")?)
        .args(["-fsSL", "--proto", "=https", "--proto-redir", "=https"])
        .args(["--max-time", "120", "-A", "popit-updater", url])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("curl.exe: {e}"))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let said = String::from_utf8_lossy(&out.stderr);
    Err(curl_says(&said).map_or_else(|| format!("download failed ({})", out.status), String::from))
}

fn curl_says(stderr: &str) -> Option<&str> {
    let text = stderr.trim();
    let text = text
        .strip_prefix("curl: (")
        .and_then(|rest| rest.split_once(") "))
        .map_or(text, |(_, reason)| reason);
    (!text.is_empty()).then_some(text)
}

fn parse_digest(text: &str) -> Option<String> {
    let word = text.split_whitespace().next()?.to_ascii_lowercase();
    (word.len() == 64 && word.bytes().all(|b| b.is_ascii_hexdigit())).then_some(word)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn install_blocking(release: &Release) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let body = fetch(&release.exe_url)?;
    verify(&body, &String::from_utf8_lossy(&fetch(&release.sha_url)?))?;
    swap(&exe, &body)?;
    Command::new(&exe)
        .args([crate::win::BACKGROUND_ARG, crate::win::AFTER_UPDATE_ARG])
        .arg(std::process::id().to_string())
        .spawn()
        .map(drop)
        .map_err(|e| {
            undo_swap(&exe);
            format!("could not start the new version: {e}")
        })
}

fn verify(body: &[u8], sha_text: &str) -> Result<(), String> {
    let want = parse_digest(sha_text).ok_or("the checksum file is not a SHA-256 digest")?;
    if hex(&Sha256::digest(body)) != want {
        return Err("the download does not match its checksum".into());
    }
    if body.len() < 100_000 || !body.starts_with(b"MZ") {
        return Err("the download is not a Windows program".into());
    }
    Ok(())
}

fn undo_swap(exe: &Path) {
    let _ = std::fs::rename(exe.with_file_name(OLD_EXE), exe);
}

/// A scanner or an exiting process can hold a file for a moment.
fn retry<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    const TRIES: u32 = 20;
    let pause = if cfg!(test) {
        Duration::ZERO
    } else {
        Duration::from_millis(250)
    };
    let mut tried = 1;
    loop {
        match op() {
            Err(_) if tried < TRIES => {
                tried += 1;
                std::thread::sleep(pause);
            }
            done => return done,
        }
    }
}

fn swap(exe: &Path, body: &[u8]) -> Result<(), String> {
    let (new, old) = (exe.with_file_name(NEW_EXE), exe.with_file_name(OLD_EXE));
    let written = std::fs::File::create(&new).and_then(|mut f| {
        f.write_all(body)?;
        // Without this a power cut can keep the rename but lose the data: popit.exe would be empty.
        f.sync_all()
    });
    written.map_err(|e| format!("{}: {e}", new.display()))?;
    // A running exe can be renamed but not overwritten.
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).map_err(|e| format!("{}: {e}", exe.display()))?;
    if let Err(e) = retry(|| std::fs::rename(&new, exe)) {
        undo_swap(exe);
        return Err(format!("{}: {e}", exe.display()));
    }
    Ok(())
}

pub fn delete_leftovers_after_a_good_start() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    std::thread::spawn(move || {
        std::thread::sleep(GOOD_START_AFTER);
        remove_leftovers(&exe);
    });
}

fn remove_leftovers(exe: &Path) {
    for name in [OLD_EXE, NEW_EXE] {
        let path = exe.with_file_name(name);
        let _ = retry(|| {
            if path.exists() {
                std::fs::remove_file(&path)
            } else {
                Ok(())
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool, with_assets: bool) -> String {
        let assets = if with_assets {
            format!(
                r#"[{{"name":"popit.exe","browser_download_url":"{DOWNLOAD_PREFIX}{tag}/popit.exe"}},
                    {{"name":"popit.exe.sha256","browser_download_url":"{DOWNLOAD_PREFIX}{tag}/popit.exe.sha256"}}]"#
            )
        } else {
            "[]".into()
        };
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":{prerelease},"assets":{assets}}}"#
        )
    }

    fn list(items: &[String]) -> String {
        format!("[{}]", items.join(","))
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn stable_channel_skips_prereleases() {
        let json = list(&[
            release("v0.3.0-beta.1", true, true),
            release("v0.2.0", false, true),
        ]);
        let got = newest(&json, false, &v("0.1.0")).unwrap().unwrap();
        assert_eq!(got.version, v("0.2.0"));
        assert!(got.exe_url.ends_with("v0.2.0/popit.exe"));
    }

    #[test]
    fn prerelease_channel_takes_the_highest_and_orders_betas_below_final() {
        let json = list(&[
            release("v0.3.0-beta.1", true, true),
            release("v0.3.0-beta.2", true, true),
            release("v0.2.0", false, true),
        ]);
        assert_eq!(
            newest(&json, true, &v("0.1.0")).unwrap().unwrap().version,
            v("0.3.0-beta.2")
        );
        let json = list(&[
            release("v0.3.0-beta.2", true, true),
            release("v0.3.0", false, true),
        ]);
        assert_eq!(
            newest(&json, true, &v("0.2.0")).unwrap().unwrap().version,
            v("0.3.0")
        );
    }

    #[test]
    fn nothing_newer_means_none() {
        let json = list(&[release("v0.1.0", false, true)]);
        assert_eq!(newest(&json, true, &v("0.1.0")).unwrap(), None);
        assert_eq!(newest(&json, true, &v("0.2.0-beta.1")).unwrap(), None);
    }

    #[test]
    fn a_stable_build_is_offered_the_final_of_its_own_beta() {
        let json = list(&[release("v0.2.0", false, true)]);
        assert!(newest(&json, false, &v("0.2.0-beta.1")).unwrap().is_some());
    }

    #[test]
    fn releases_without_both_assets_or_from_elsewhere_are_ignored() {
        let foreign =
            release("v0.9.0", false, true).replace(DOWNLOAD_PREFIX, "https://evil.example/");
        let json = list(&[release("v0.5.0", false, false), foreign]);
        assert_eq!(newest(&json, false, &v("0.1.0")).unwrap(), None);
        assert!(newest("not json", false, &v("0.1.0")).is_err());
    }

    #[test]
    #[ignore = "needs the network, and a repository with no release newer than this build"]
    fn live_check_reaches_github() {
        assert_eq!(check_blocking(true), Ok(None));
    }

    #[test]
    fn swap_replaces_the_exe_and_keeps_the_old_one() {
        let dir = std::env::temp_dir().join(format!("popit-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("popit.exe");
        std::fs::write(&exe, b"old").unwrap();
        swap(&exe, b"new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("popit.old.exe")).unwrap(), b"old");
        std::fs::create_dir(dir.join("popit.new.exe")).unwrap();
        assert!(swap(&exe, b"newer").is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn leftovers_are_removed_next_to_the_exe() {
        let dir = std::env::temp_dir().join(format!("popit-leftovers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("popit.exe");
        for name in ["popit.exe", OLD_EXE, NEW_EXE] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        remove_leftovers(&exe);
        assert!(!dir.join(OLD_EXE).exists() && !dir.join(NEW_EXE).exists());
        remove_leftovers(&exe);
        assert!(exe.exists(), "the running exe stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retry_stops_at_the_first_success_and_gives_up_after_twenty_tries() {
        let mut calls = 0;
        let busy_twice = retry(|| {
            calls += 1;
            if calls < 3 {
                Err(io::Error::other("busy"))
            } else {
                Ok(calls)
            }
        });
        assert_eq!(busy_twice.unwrap(), 3);
        calls = 0;
        let never = retry(|| {
            calls += 1;
            Err::<(), _>(io::Error::other("busy"))
        });
        assert!(never.is_err());
        assert_eq!(calls, 20);
    }

    #[test]
    fn verify_rejects_a_bad_download() {
        let mut exe = b"MZ".to_vec();
        exe.resize(100_000, 7);
        let sum = |b: &[u8]| format!("{}  popit.exe\r\n", hex(&Sha256::digest(b)));
        assert_eq!(verify(&exe, &sum(&exe)), Ok(()));
        assert!(verify(&exe, &sum(b"other")).is_err(), "wrong digest");
        assert!(verify(&exe, "nope").is_err(), "not a digest");
        let short = &exe[..99_999];
        assert!(verify(short, &sum(short)).is_err(), "too short");
        let mut text = exe.clone();
        text[0] = b'X';
        assert!(verify(&text, &sum(&text)).is_err(), "not MZ");
    }

    #[test]
    fn the_exe_resource_carries_the_package_version() {
        let rc = include_str!("../assets/popit.rc");
        let ver = v(VERSION);
        for want in [
            format!("FILEVERSION {},{},{},0", ver.major, ver.minor, ver.patch),
            format!("PRODUCTVERSION {},{},{},0", ver.major, ver.minor, ver.patch),
            format!("VALUE \"FileVersion\", \"{VERSION}\""),
            format!("VALUE \"ProductVersion\", \"{VERSION}\""),
        ] {
            assert!(rc.contains(&want), "assets/popit.rc lacks `{want}`");
        }
    }

    #[test]
    fn curl_says_drops_its_prefix_and_its_line_end() {
        assert_eq!(
            curl_says("curl: (6) Could not resolve host: api.github.com\r\n"),
            Some("Could not resolve host: api.github.com")
        );
        assert_eq!(
            curl_says("curl: option -x: is unknown"),
            Some("curl: option -x: is unknown")
        );
        assert_eq!(curl_says("  \r\n"), None);
    }

    #[test]
    fn digest_is_the_first_word() {
        let d = "A".repeat(64);
        assert_eq!(
            parse_digest(&format!("{d}  popit.exe\n")),
            Some(d.to_lowercase())
        );
        assert_eq!(parse_digest("short"), None);
        assert_eq!(parse_digest(&"z".repeat(64)), None);
    }
}
