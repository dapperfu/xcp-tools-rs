//! The tools inside this program (see `build.rs`). A process needs a file, so
//! a tool is written to the user's cache folder when it is first started.

use std::io;
use std::path::{Path, PathBuf};
use std::{env, fs};

include!(concat!(env!("OUT_DIR"), "/bundle.rs"));

/// The user's cache folder for this program.
fn cache() -> PathBuf {
    let base = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".cache")))
    };
    base.unwrap_or_else(env::temp_dir).join("xcp-tools")
}

fn folder(cache: &Path) -> PathBuf {
    cache.join(format!("bundle-{ID}"))
}

/// Where the bundled `file` is, or will be once `unpack` has run.
pub fn path(file: &str) -> Option<PathBuf> {
    FILES
        .iter()
        .any(|(name, _)| *name == file)
        .then(|| folder(&cache()).join(file))
}

/// Writes the bundled file that belongs at `path`, unless it is there
/// already. Does nothing for the path of a tool that is not from the bundle.
pub fn unpack(path: &Path) -> io::Result<()> {
    unpack_in(&cache(), FILES, path)
}

fn unpack_in(cache: &Path, files: &[(&str, &[u8])], path: &Path) -> io::Result<()> {
    let dir = folder(cache);
    let Some((name, data)) = files.iter().find(|(name, _)| dir.join(name) == path) else {
        return Ok(());
    };
    // Compared, not only looked for: a file cut short or changed is replaced.
    if fs::read(path).is_ok_and(|now| now == *data) {
        return Ok(());
    }
    fs::create_dir_all(&dir)?;
    let new = dir.join(format!("{name}.{}.new", std::process::id()));
    fs::write(&new, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&new, fs::Permissions::from_mode(0o755))?;
    }
    let renamed = fs::rename(&new, path);
    if renamed.is_err() {
        let _ = fs::remove_file(&new);
    }
    renamed?;
    remove_old(cache, &dir);
    Ok(())
}

/// Removes the bundles of other versions. One whose tool still runs stays.
fn remove_old(cache: &Path, current: &Path) {
    for entry in fs::read_dir(cache).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if entry.path() != current && name.to_string_lossy().starts_with("bundle-") {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_once_repairs_and_removes_old_bundles() {
        let cache = env::temp_dir().join(format!("xcp-gui-bundle-{}", std::process::id()));
        let files: &[(&str, &[u8])] = &[("tool", b"program"), ("tool.a2l", b"text")];
        let old = cache.join("bundle-old");
        let other = cache.join("something-else");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&other).unwrap();
        let tool = folder(&cache).join("tool");

        unpack_in(&cache, files, &tool).unwrap();
        assert_eq!(fs::read(&tool).unwrap(), b"program");
        assert!(!old.exists() && other.exists());
        fs::write(&tool, b"prog").unwrap();
        unpack_in(&cache, files, &tool).unwrap();
        assert_eq!(fs::read(&tool).unwrap(), b"program");
        assert_eq!(fs::read_dir(folder(&cache)).unwrap().count(), 1);

        // A tool from elsewhere is left alone.
        let elsewhere = cache.join("tool");
        unpack_in(&cache, files, &elsewhere).unwrap();
        assert!(!elsewhere.exists());
        fs::remove_dir_all(&cache).unwrap();
    }
}
