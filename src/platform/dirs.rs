//! Per-user data and cache directories.
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Os {
    Mac,
    Linux,
    Other,
}

const CURRENT: Os = if cfg!(target_os = "macos") {
    Os::Mac
} else if cfg!(target_os = "linux") {
    Os::Linux
} else {
    Os::Other
};

/// The directory for per-user application data, or `None` without `HOME`.
pub fn data_local_dir() -> Option<PathBuf> {
    data_local_dir_for(
        CURRENT,
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("XDG_DATA_HOME").as_deref(),
    )
}

pub(crate) fn data_local_dir_for(
    os: Os,
    home: Option<&OsStr>,
    xdg_data_home: Option<&OsStr>,
) -> Option<PathBuf> {
    let home = Path::new(home.filter(|home| !home.is_empty())?);
    match os {
        Os::Mac => Some(home.join("Library/Application Support")),
        Os::Linux => Some(
            xdg_data_home
                .map(Path::new)
                .filter(|path| path.is_absolute())
                .map_or_else(|| home.join(".local/share"), Path::to_path_buf),
        ),
        Os::Other => None,
    }
}

pub(crate) fn cache_dir() -> Option<PathBuf> {
    cache_dir_for(
        CURRENT,
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("XDG_CACHE_HOME").as_deref(),
    )
}

pub(crate) fn cache_dir_for(
    os: Os,
    home: Option<&OsStr>,
    xdg_cache_home: Option<&OsStr>,
) -> Option<PathBuf> {
    let home = Path::new(home.filter(|home| !home.is_empty())?);
    match os {
        Os::Mac => Some(home.join("Library/Caches")),
        Os::Linux => Some(
            xdg_cache_home
                .map(Path::new)
                .filter(|path| path.is_absolute())
                .map_or_else(|| home.join(".cache"), Path::to_path_buf),
        ),
        Os::Other => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn os(value: &str) -> Option<&OsStr> {
        Some(OsStr::new(value))
    }

    #[test]
    fn adr0039_i6_macos_uses_application_support() {
        assert_eq!(
            data_local_dir_for(Os::Mac, os("/h"), os("/x")).as_deref(),
            Some(Path::new("/h/Library/Application Support"))
        );
    }

    #[test]
    fn adr0039_i6_linux_prefers_an_absolute_xdg_data_home() {
        assert_eq!(
            data_local_dir_for(Os::Linux, os("/h"), os("/x")).as_deref(),
            Some(Path::new("/x"))
        );
        for xdg in [None, os("relative"), os("")] {
            assert_eq!(
                data_local_dir_for(Os::Linux, os("/h"), xdg).as_deref(),
                Some(Path::new("/h/.local/share")),
                "{xdg:?}"
            );
        }
    }

    #[test]
    fn adr0039_i6_missing_or_empty_home_gives_none() {
        for target in [Os::Mac, Os::Linux, Os::Other] {
            for xdg in [None, os("/x")] {
                assert_eq!(data_local_dir_for(target, None, xdg), None);
                assert_eq!(data_local_dir_for(target, os(""), xdg), None);
            }
        }
        assert_eq!(data_local_dir_for(Os::Other, os("/h"), os("/x")), None);
    }
    #[test]
    fn adr0041_i7_cache_dir_uses_the_platform_defaults_and_absolute_linux_override() {
        assert_eq!(
            cache_dir_for(Os::Mac, os("/h"), os("/x")).as_deref(),
            Some(Path::new("/h/Library/Caches"))
        );
        assert_eq!(
            cache_dir_for(Os::Linux, os("/h"), os("/x")).as_deref(),
            Some(Path::new("/x"))
        );
        for xdg in [None, os(""), os("relative")] {
            assert_eq!(
                cache_dir_for(Os::Linux, os("/h"), xdg).as_deref(),
                Some(Path::new("/h/.cache"))
            );
        }
        for target in [Os::Mac, Os::Linux, Os::Other] {
            assert_eq!(cache_dir_for(target, None, os("/x")), None);
            assert_eq!(cache_dir_for(target, os(""), os("/x")), None);
        }
        assert_eq!(cache_dir_for(Os::Other, os("/h"), os("/x")), None);
    }
}
