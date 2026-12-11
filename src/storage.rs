//! Executable-relative portable storage. No directory uses the process CWD.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

#[derive(Debug)]
enum ExecutablePathError {
    Canonicalize {
        executable: PathBuf,
        source: io::Error,
    },
    Io(io::Error),
}

impl ExecutablePathError {
    fn into_io_error(self) -> io::Error {
        match self {
            Self::Canonicalize { source, .. } | Self::Io(source) => source,
        }
    }
}

impl From<io::Error> for ExecutablePathError {
    fn from(source: io::Error) -> Self {
        Self::Io(source)
    }
}

impl std::fmt::Display for ExecutablePathError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Canonicalize { executable, source } => write!(
                formatter,
                "Cannot canonicalize installation executable '{}': {source}",
                executable.display()
            ),
            Self::Io(source) => source.fmt(formatter),
        }
    }
}

impl std::error::Error for ExecutablePathError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Canonicalize { source, .. } | Self::Io(source) => Some(source),
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppPaths {
    root: PathBuf,
    data: PathBuf,
    database: PathBuf,
    settings: PathBuf,
    cache: PathBuf,
    logs: PathBuf,
    temp: PathBuf,
    sqlite_temp: PathBuf,
}

impl AppPaths {
    pub fn from_current_exe() -> io::Result<Self> {
        Self::from_executable(&std::env::current_exe()?)
    }

    /// Adds context only at the application error boundary, retaining the OS cause.
    pub(crate) fn from_current_exe_for_startup() -> Result<Self, Box<dyn std::error::Error>> {
        let executable = std::env::current_exe()?;
        Ok(Self::resolve_executable(&executable, |path| {
            fs::canonicalize(path)
        })?)
    }

    /// Resolves an existing absolute executable, including installation-root aliases.
    /// Relative paths are rejected so callers cannot accidentally adopt the CWD.
    pub fn from_executable(executable: &Path) -> io::Result<Self> {
        Self::resolve_executable(executable, |path| fs::canonicalize(path))
            .map_err(ExecutablePathError::into_io_error)
    }

    fn resolve_executable(
        executable: &Path,
        canonicalize: impl FnOnce(&Path) -> io::Result<PathBuf>,
    ) -> Result<Self, ExecutablePathError> {
        if !executable.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Executable path must be absolute",
            )
            .into());
        }
        let executable =
            canonicalize(executable).map_err(|source| ExecutablePathError::Canonicalize {
                executable: executable.to_path_buf(),
                source,
            })?;
        if !fs::metadata(&executable)?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Executable path must identify a regular file",
            )
            .into());
        }
        let root = executable
            .parent()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Executable has no installation directory",
                )
            })?
            .to_path_buf();
        let data = root.join("data");
        Ok(Self {
            database: data.join("library.db"),
            settings: data.join("settings.json"),
            cache: data.join("cache"),
            logs: data.join("logs"),
            temp: data.join("tmp"),
            sqlite_temp: data.join("tmp").join("sqlite"),
            root,
            data,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn data_dir(&self) -> &Path {
        &self.data
    }
    pub fn database_path(&self) -> &Path {
        &self.database
    }
    pub fn settings_path(&self) -> &Path {
        &self.settings
    }
    pub fn cache_dir(&self) -> &Path {
        &self.cache
    }
    pub fn logs_dir(&self) -> &Path {
        &self.logs
    }
    pub fn temp_dir(&self) -> &Path {
        &self.temp
    }
    pub fn sqlite_temp_dir(&self) -> &Path {
        &self.sqlite_temp
    }

    /// Internal recovery copy retains the same installation and temp confinement.
    pub(crate) fn recovery_paths(&self) -> Self {
        let mut paths = self.clone();
        paths.database = self.sqlite_temp.join("kp-recovery").join("library.db");
        paths
    }

    /// Validate the complete fixed SQLite set before recovery/open/delete work.
    /// This is a bounded snapshot check, not a concurrent-alias security sandbox.
    /// Missing artifacts remain valid creation candidates; actual opened native
    /// handles are checked separately. No aliases are enumerated or removed.
    pub(crate) fn validate_sqlite_artifacts(&self) -> io::Result<()> {
        for suffix in ["", "-journal", "-wal", "-shm"] {
            let mut name = self.database.as_os_str().to_os_string();
            name.push(suffix);
            let path = PathBuf::from(name);
            self.validate_data_path(&path)?;
            crate::platform::validate_database_path(&path)?;
        }
        Ok(())
    }

    /// Creates only app-owned directories. Denied storage is returned to the caller.
    pub fn ensure_directories(&self) -> io::Result<()> {
        for directory in [
            &self.data,
            &self.cache,
            &self.logs,
            &self.temp,
            &self.sqlite_temp,
        ] {
            self.validate_data_path(directory)?;
            match fs::create_dir(directory) {
                Ok(()) => (),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                Err(error) => return Err(error),
            }
            self.validate_data_path(directory)?;
            if !fs::symlink_metadata(directory)?.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "App storage directory is occupied by a non-directory",
                ));
            }
        }
        Ok(())
    }

    /// Constrains a named DB, journal, cache or staging path below data.
    /// Existing app-owned components must not be symlinks or Windows reparse points.
    /// This defends against pre-existing redirection; it is not a sandbox against
    /// another process concurrently replacing directory entries during an I/O call.
    pub fn validate_data_path(&self, path: &Path) -> io::Result<()> {
        let relative = path.strip_prefix(&self.root).map_err(|_| {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                "App storage path is outside the installation directory",
            )
        })?;
        let mut components = relative.components();
        if components.next() != Some(Component::Normal(std::ffi::OsStr::new("data"))) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "App storage path is outside the data directory",
            ));
        }
        let mut current = self.root.join("data");
        check_component(&current)?;
        for component in components {
            let Component::Normal(component) = component else {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "App storage path contains a non-normal component",
                ));
            };
            current.push(component);
            check_component(&current)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../dev/tests/startup_path_context_20261014.rs"]
mod startup_path_context;

fn check_component(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            let redirected = crate::platform::is_redirected(&metadata);
            if redirected {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "App storage contains a symlink or reparse point",
                ));
            }
            Ok(())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}
