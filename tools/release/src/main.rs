use std::{env, error::Error, fs, path::Path, process::Command};

use semver::Version;
use serde_json::Value;
use toml_edit::{value, DocumentMut};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const MANIFEST: &str = "Cargo.toml";
const CONFIG: &str = "src-tauri/tauri.conf.json";
const LOCKFILE: &str = "Cargo.lock";

fn main() -> std::process::ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let dry_run = match args.as_slice() {
        [] => false,
        [arg] if arg == "--dry-run" => true,
        [arg] if arg == "--help" || arg == "-h" => {
            println!("Usage: cargo app-release [--dry-run]");
            return std::process::ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("Usage: cargo app-release [--dry-run]");
            return std::process::ExitCode::FAILURE;
        }
    };

    match release(dry_run) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Release stopped: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn release(dry_run: bool) -> Result<()> {
    let root = git(&env::current_dir()?, &["rev-parse", "--show-toplevel"])?;
    let root = Path::new(&root);
    if git(root, &["branch", "--show-current"])? != "main" {
        return Err("Switch to main before running the release command.".into());
    }
    if !git(root, &["status", "--porcelain"])?.is_empty() {
        return Err("Commit or stash your changes before releasing.".into());
    }

    let manifest = fs::read_to_string(root.join(MANIFEST))?.parse::<DocumentMut>()?;
    let config = serde_json::from_slice::<Value>(&fs::read(root.join(CONFIG))?)?;
    let current_version = manifest["workspace"]["package"]["version"]
        .as_str()
        .ok_or("Missing workspace version in Cargo.toml.")?;
    if config["version"].as_str() != Some(current_version) {
        return Err("Cargo.toml and src-tauri/tauri.conf.json must have the same version.".into());
    }
    let current = current_version.parse::<Version>()?;

    git(root, &["fetch", "--no-tags", "origin", "refs/heads/main"])?;
    if git(root, &["merge-base", "FETCH_HEAD", "HEAD"])? != git(root, &["rev-parse", "FETCH_HEAD"])?
    {
        return Err("Local main is behind or has diverged from origin/main. Sync it first.".into());
    }

    let remote_tags = git(root, &["ls-remote", "--tags", "--refs", "origin"])?;
    let on_remote = |tag: &str| {
        let wanted = format!("refs/tags/{tag}");
        remote_tags.lines().any(|line| {
            line.split_once('\t')
                .is_some_and(|(_, name)| name == wanted)
        })
    };
    let version = next_version(&current, on_remote(&format!("v{current}")))?;
    let tag = format!("v{version}");
    if on_remote(&tag) {
        return Err(format!("{tag} already exists on origin. Check the version on main.").into());
    }

    let local_tag = !git(root, &["tag", "--list", &tag])?.is_empty();
    if local_tag
        && (version != current
            || git(root, &["rev-parse", &format!("refs/tags/{tag}^{{commit}}")])?
                != git(root, &["rev-parse", "HEAD"])?)
    {
        return Err(
            format!("Local tag {tag} already exists and does not match this release.").into(),
        );
    }

    if dry_run {
        println!(
            "Would release {tag} from main{}.",
            if local_tag {
                " (retrying the existing local tag)"
            } else {
                ""
            }
        );
        return Ok(());
    }

    if version != current {
        bump_versions(root, manifest, config, &version)?;
        git(root, &["add", "--", MANIFEST, CONFIG, LOCKFILE])?;
        git(root, &["commit", "-m", &format!("Release {tag}")])?;
    }
    if !local_tag {
        git(
            root,
            &["tag", "-a", &tag, "-m", &format!("UnCapture {tag}")],
        )?;
    }

    let tag_ref = format!("refs/tags/{tag}");
    if let Err(error) = git(
        root,
        &[
            "push",
            "--atomic",
            "origin",
            "refs/heads/main:refs/heads/main",
            &format!("{tag_ref}:{tag_ref}"),
        ],
    ) {
        return Err(format!("{error}\nLocal {tag} was kept. After fixing the push, run cargo app-release again to retry.").into());
    }
    println!("Pushed {tag}. GitHub Actions will build the installers and attach them to a draft release.");
    Ok(())
}

fn next_version(current: &Version, already_tagged: bool) -> Result<Version> {
    if !current.pre.is_empty() || !current.build.is_empty() {
        return Err("Use a plain MAJOR.MINOR.PATCH version for automatic releases.".into());
    }
    let mut next = current.clone();
    if already_tagged {
        next.patch = next.patch.checked_add(1).ok_or("Patch version overflow.")?;
    }
    Ok(next)
}

fn bump_versions(
    root: &Path,
    mut manifest: DocumentMut,
    mut config: Value,
    version: &Version,
) -> Result<()> {
    let files = [MANIFEST, CONFIG, LOCKFILE];
    let originals = files.map(|file| fs::read(root.join(file)));
    let [manifest_original, config_original, lockfile_original] = originals;
    let originals = [manifest_original?, config_original?, lockfile_original?];
    let mut update = || -> Result<()> {
        manifest["workspace"]["package"]["version"] = value(version.to_string());
        config["version"] = Value::String(version.to_string());
        fs::write(root.join(MANIFEST), manifest.to_string())?;
        fs::write(
            root.join(CONFIG),
            format!("{}\n", serde_json::to_string_pretty(&config)?),
        )?;
        let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let status = Command::new(cargo)
            .current_dir(root)
            .args(["update", "--workspace"])
            .status()?;
        if !status.success() {
            return Err("Could not update Cargo.lock.".into());
        }
        Ok(())
    };
    if let Err(error) = update() {
        for (file, original) in files.into_iter().zip(originals) {
            if let Err(restore_error) = fs::write(root.join(file), original) {
                eprintln!("Could not restore {file}: {restore_error}");
            }
        }
        return Err(error);
    }
    Ok(())
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git").current_dir(root).args(args).output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git {} failed: {}", args.join(" "), stderr.trim()).into());
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releases_current_version_first_then_increments_the_patch() {
        let current = Version::new(0, 1, 13);
        assert_eq!(next_version(&current, false).unwrap(), current);
        assert_eq!(
            next_version(&current, true).unwrap(),
            Version::new(0, 1, 14)
        );
    }

    #[test]
    fn rejects_prereleases_and_patch_overflow() {
        assert!(next_version(&"0.1.13-rc.1".parse().unwrap(), false).is_err());
        assert!(next_version(&Version::new(0, 1, u64::MAX), true).is_err());
    }
}
