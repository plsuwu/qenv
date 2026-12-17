//! Functions for locating `.env` files and merging them with the process environment.
//!
//! Variables set in the process environment always take precedence over values from a file, and
//! repeated keys within a file will use last value.
//!
//! Only writes into the process environment when explicitly requested via the
//! [`load_into_process_env`] function.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{env, error, fmt, fs, io};

use crate::parse::{ParseError, parse};

pub const DEFAULT_FILENAME: &str = ".env";

#[derive(Debug)]
#[non_exhaustive]
pub enum LoadError {
    /// Failed to resolve the current directory
    CurrentDir(io::Error),
    /// File exists but couldn't be read
    Read { path: PathBuf, source: io::Error },
    /// File exists and could be read, but its contents couldn't be parsed
    Parse { path: PathBuf, source: ParseError },
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::CurrentDir(e) => write!(f, "couldn't determine the current directory: {e}"),
            LoadError::Read { path, source } => {
                write!(f, "couldn't read {}: {source}", path.display())
            }
            LoadError::Parse { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl error::Error for LoadError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            LoadError::CurrentDir(source) | LoadError::Read { source, .. } => Some(source),
            LoadError::Parse { source, .. } => Some(source),
        }
    }
}

/// Loads the closest `.env` file (searching upwards from the current directory), then overlays
/// the process environment on top of it.
///
/// This function **does not** consider a missing `.env` file to be erroneous. Use
/// [`Env::source`](crate::Env::source) to find out which file, if any, was read.
///
/// ```no_run
/// let vars = qenv::load::load()?;
/// let url = vars.get("DATABASE_URL");
/// # Ok::<(), qenv::load::LoadError>(())
/// ```
pub fn load() -> Result<HashMap<String, String>, LoadError> {
    Ok(load_with_source()?.0)
}

/// [`load`], also returning the path of the file that was read (if one was found)
pub(crate) fn load_with_source() -> Result<(HashMap<String, String>, Option<PathBuf>), LoadError> {
    let cwd = env::current_dir().map_err(LoadError::CurrentDir)?;
    load_upwards(&cwd)
}

/// Loads the file at `path` as a `.env` file, then overlays the process environment on top of it.
///
/// This function **does** consider a missing file at `path` to be erroneous.
pub fn load_from(path: impl AsRef<Path>) -> Result<HashMap<String, String>, LoadError> {
    Ok(merge(read(path.as_ref())?, env::vars_os()))
}

/// Writes the closest `.env` file into the process environment, without overriding variables that
/// are already set
///
/// Returns the path of the file that was applied, or `None` if there wasn't one.
///
/// Note that this is only needed for code that reads the process environment itself (e.g.
/// `RUST_LOG` through `tracing_subscriber::EnvFilter`); the thread-safe [`load`] should be
/// preferred otherwise.
///
/// # Safety
///
/// This calls [`std::env::set_var`], so the same requirements apply here: no other thread should
/// read or write to the environment while it runs.
pub unsafe fn load_into_process_env() -> Result<Option<PathBuf>, LoadError> {
    let cwd = env::current_dir().map_err(LoadError::CurrentDir)?;
    let Some(path) = find(&cwd) else {
        return Ok(None);
    };
    let entries = read(&path)?;

    unsafe { apply(entries) };
    Ok(Some(path))
}

/// Searches `start` and each of its ancestor directories, returning the closest file with the
/// name `.env`.
pub(crate) fn find(start: &Path) -> Option<PathBuf> {
    find_named(start, DEFAULT_FILENAME)
}

/// Searches `start` and each of its ancestor directories, returning the closest file given by
/// `name`.
pub(crate) fn find_named(start: &Path, name: &str) -> Option<PathBuf> {
    start
        .ancestors()
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

/// Same as [`load_with_source`], but searches from the directory given by `start` instead of the
/// current directory.
pub(crate) fn load_upwards(
    start: &Path,
) -> Result<(HashMap<String, String>, Option<PathBuf>), LoadError> {
    let source = find(start);
    let file = match &source {
        Some(path) => read(path)?,
        None => Vec::new(),
    };
    Ok((merge(file, env::vars_os()), source))
}

/// Reads and parses the file at `path`, returning its entries in file order.
pub(crate) fn read(path: &Path) -> Result<Vec<(String, String)>, LoadError> {
    let src = fs::read_to_string(path).map_err(|source| LoadError::Read {
        path: path.to_owned(),
        source,
    })?;

    parse(&src).map_err(|source| LoadError::Parse {
        path: path.to_owned(),
        source,
    })
}

pub(crate) fn merge(
    file: Vec<(String, String)>,
    process: impl IntoIterator<Item = (OsString, OsString)>,
) -> HashMap<String, String> {
    let mut vars: HashMap<String, String> = file.into_iter().collect();

    for (key, value) in process {
        let Ok(key) = key.into_string() else {
            continue;
        };
        match value.into_string() {
            Ok(value) => _ = vars.insert(key, value),
            Err(_) => _ = vars.remove(&key),
        }
    }

    vars
}

pub(crate) unsafe fn apply(entries: Vec<(String, String)>) {
    let entries: HashMap<String, String> = entries.into_iter().collect();

    for (key, value) in entries {
        if value.contains('\0') || env::var_os(&key).is_some() {
            continue;
        }

        unsafe { env::set_var(key, value) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::error::Error;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::parse::ErrorKind;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!("qenv-test-{}-{n}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            TempDir(path)
        }

        fn path(&self, rel: &str) -> PathBuf {
            self.0.join(rel)
        }

        fn mkdir(&self, rel: &str) -> PathBuf {
            let path = self.path(rel);
            fs::create_dir_all(&path).unwrap();
            path
        }

        fn write(&self, rel: &str, contents: &str) -> PathBuf {
            let path = self.path(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, contents).unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn os_pairs(list: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        list.iter().map(|(k, v)| (k.into(), v.into())).collect()
    }

    #[test]
    fn find_returns_closest_file() {
        let dir = TempDir::new();
        let root = dir.write(".env", "");
        let closer = dir.write("a/.env", "");

        // a directory called `.env` shouldn't count as a file
        dir.mkdir("a/b/.env");
        let deep = dir.mkdir("a/b/c");

        assert_eq!(find(&deep), Some(closer.clone()));
        assert_eq!(find(&dir.path("a")), Some(closer));
        assert_eq!(find(&dir.0), Some(root));
    }

    #[test]
    fn find_named_uses_given_name() {
        let dir = TempDir::new();
        let other = dir.write(".env.other", "");
        dir.write("a/.env", "");
        let start = dir.mkdir("a/b");

        assert_eq!(find_named(&start, ".env.other"), Some(other));
        let missing = format!(".env.qenv-missing-{}", std::process::id());
        assert_eq!(find_named(&start, &missing), None);
    }

    #[test]
    fn merge_prefers_process_and_later_duplicates() {
        let vars = merge(
            pairs(&[("A", "1"), ("A", "2"), ("B", "file"), ("D", "file")]),
            os_pairs(&[("B", "process"), ("C", "process")]),
        );

        let expected: HashMap<String, String> = pairs(&[
            ("A", "2"),
            ("B", "process"),
            ("C", "process"),
            ("D", "file"),
        ])
        .into_iter()
        .collect();
        assert_eq!(vars, expected);
    }

    #[cfg(unix)]
    #[test]
    fn merge_handles_non_utf8_process_variables() {
        use std::os::unix::ffi::OsStringExt;

        let bad = || OsString::from_vec(vec![0xff, 0xfe]);
        let vars = merge(
            pairs(&[("A", "file"), ("B", "file")]),
            [
                ("A".into(), bad()),
                (bad(), "x".into()),
                ("C".into(), "process".into()),
            ],
        );

        let expected: HashMap<String, String> = pairs(&[("B", "file"), ("C", "process")])
            .into_iter()
            .collect();
        assert_eq!(vars, expected);
    }

    #[test]
    fn read_parses_file() {
        let dir = TempDir::new();
        let path = dir.write(".env", "A=1\nB='two'\n");
        assert_eq!(read(&path).unwrap(), pairs(&[("A", "1"), ("B", "two")]));
    }

    #[test]
    fn read_reports_missing_files() {
        let dir = TempDir::new();
        let path = dir.path(".env");

        let err = read(&path).unwrap_err();
        assert!(
            matches!(
                &err,
                LoadError::Read { path: p, source }
                if *p == path
                    && source.kind() == io::ErrorKind::NotFound
            ),
            "{err:?}"
        );
        assert!(
            err.to_string()
                .starts_with(&format!("couldn't read {}: ", path.display()))
        );
        assert!(err.source().is_some());
    }

    #[test]
    fn read_reports_parse_errors_with_path() {
        let dir = TempDir::new();
        let path = dir.write(".env", "A=1\nB\n");

        let err = read(&path).unwrap_err();
        assert!(
            matches!(
                &err,
                LoadError::Parse { path: p, source }
                if *p == path && source.line == 2
                    && source.kind == ErrorKind::MissingEquals
            ),
            "{err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!("{}: line 2: expected `=` after key", path.display())
        );
        assert!(err.source().is_some());
    }

    #[test]
    fn current_dir_errors_display_their_cause() {
        let err = LoadError::CurrentDir(io::Error::other("gone"));
        assert_eq!(
            err.to_string(),
            "couldn't determine the current directory: gone"
        );
        assert!(err.source().is_some());
    }

    #[test]
    fn load_upwards_overlays_process_environment() {
        let dir = TempDir::new();
        dir.write(
            ".env",
            "QENV_TEST_UPWARDS_FILE=file\nQENV_TEST_UPWARDS_BOTH=file\n",
        );
        let start = dir.mkdir("nested");

        temp_env::with_vars(
            [
                ("QENV_TEST_UPWARDS_FILE", None),
                ("QENV_TEST_UPWARDS_BOTH", Some("process")),
            ],
            || {
                let (vars, source) = load_upwards(&start).unwrap();
                assert_eq!(vars["QENV_TEST_UPWARDS_FILE"], "file");
                assert_eq!(vars["QENV_TEST_UPWARDS_BOTH"], "process");
                assert_eq!(source, Some(dir.path(".env")));
            },
        );
    }

    #[test]
    fn load_upwards_reports_a_malformed_file() {
        let dir = TempDir::new();
        dir.write(".env", "NOT VALID\n");
        assert!(matches!(load_upwards(&dir.0), Err(LoadError::Parse { .. })));
    }

    #[test]
    fn load_includes_process_environment() {
        temp_env::with_var("QENV_TEST_LOAD", Some("process"), || {
            assert_eq!(load().unwrap()["QENV_TEST_LOAD"], "process");
        });
    }

    #[test]
    fn load_from_reads_named_file() {
        let dir = TempDir::new();
        let path = dir.write(
            "config/.env.other",
            "QENV_TEST_FROM_FILE=file\nQENV_TEST_FROM_BOTH=file\n",
        );

        temp_env::with_vars(
            [
                ("QENV_TEST_FROM_FILE", None),
                ("QENV_TEST_FROM_BOTH", Some("process")),
            ],
            || {
                let vars = load_from(&path).unwrap();
                assert_eq!(vars["QENV_TEST_FROM_FILE"], "file");
                assert_eq!(vars["QENV_TEST_FROM_BOTH"], "process");
            },
        );

        assert!(matches!(
            load_from(dir.path("missing")),
            Err(LoadError::Read { .. })
        ));
    }

    #[test]
    fn apply_only_sets_unset_variables() {
        temp_env::with_vars(
            [
                ("QENV_TEST_APPLY_NEW", None),
                ("QENV_TEST_APPLY_DUP", None),
                ("QENV_TEST_APPLY_NUL", None),
                ("QENV_TEST_APPLY_SET", Some("process")),
            ],
            || {
                unsafe {
                    apply(pairs(&[
                        ("QENV_TEST_APPLY_NEW", "file"),
                        ("QENV_TEST_APPLY_DUP", "first"),
                        ("QENV_TEST_APPLY_DUP", "last"),
                        ("QENV_TEST_APPLY_NUL", "a\0b"),
                        ("QENV_TEST_APPLY_SET", "file"),
                    ]))
                };

                assert_eq!(env::var("QENV_TEST_APPLY_NEW").unwrap(), "file");
                assert_eq!(env::var("QENV_TEST_APPLY_DUP").unwrap(), "last");
                assert_eq!(env::var_os("QENV_TEST_APPLY_NUL"), None);
                assert_eq!(env::var("QENV_TEST_APPLY_SET").unwrap(), "process");
            },
        );
    }
}
