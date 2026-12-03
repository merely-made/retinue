//! Check the cache location before using it for a read or an atomic replacement.

use std::env;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

pub(super) fn default_base() -> PathBuf {
    let absolute_env = |key| {
        env::var_os(key)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if cfg!(windows) {
        return absolute_env("LOCALAPPDATA")
            .or_else(|| env::home_dir().map(|home| home.join("AppData").join("Local")))
            .unwrap_or_else(env::temp_dir);
    }
    if let Some(path) = absolute_env("XDG_CACHE_HOME") {
        return path;
    }
    if let Some(home) = env::home_dir() {
        return home.join(if cfg!(target_os = "macos") {
            "Library/Caches"
        } else {
            ".cache"
        });
    }
    #[cfg(unix)]
    return env::temp_dir().join(format!("linkboy-{}", rustix::process::geteuid().as_raw()));
    #[cfg(not(unix))]
    env::temp_dir()
}

pub(super) fn entry(root: &Path, entry: &Path, create: bool) -> io::Result<PathBuf> {
    let path = entry.strip_prefix(root).map_err(io::Error::other)?;
    let digest = path.parent().expect("cache path has a digest directory");
    let name = path.file_name().expect("cache path has a filename");
    if create {
        if let Some(parent) = root.parent().filter(|path| !path.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        make_private_dir(root)?;
    }
    check_dir(root)?;
    let root = root.canonicalize()?;
    #[cfg(unix)]
    check_ancestors(&root)?;
    let directory = root.join(digest);
    if create {
        make_private_dir(&directory)?;
    }
    check_dir(&directory)?;
    Ok(directory.join(name))
}

fn make_private_dir(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

pub(super) fn is_link(info: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    info.is_symlink()
}

fn check_dir(path: &Path) -> io::Result<()> {
    let info = fs::symlink_metadata(path)?;
    if !info.is_dir() || is_link(&info) {
        return Err(unsafe_directory(path));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if info.uid() != rustix::process::geteuid().as_raw() || info.mode() & 0o022 != 0 {
            return Err(unsafe_directory(path));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn check_ancestors(root: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let uid = rustix::process::geteuid().as_raw();
    for path in root.ancestors() {
        let info = fs::symlink_metadata(path)?;
        // A sticky system directory, such as /tmp, protects entries owned by
        // this user or root. All other ancestors must deny writes to others.
        if !info.is_dir()
            || (info.uid() != 0 && info.uid() != uid)
            || (info.mode() & 0o022 != 0 && info.mode() & 0o1000 == 0)
        {
            return Err(unsafe_directory(path));
        }
    }
    Ok(())
}

fn unsafe_directory(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "firmware cache directory is not protected: {}",
            path.display()
        ),
    )
}
