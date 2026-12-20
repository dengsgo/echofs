//! Persistent GUI form state in the user's home directory (.echofs.json).
//!
//! Only the desktop GUI reads or writes this file — the headless CLI path is
//! deliberately unaffected, so scripts and explicit flags keep behaving
//! exactly as before. The file records **only** the values that differ from
//! the defaults (an absent key means "use the default"), and never the WebDAV
//! password. The one exception is the served folder: it is always written as a
//! complete path, so a remembered configuration points at the same folder no
//! matter where the app is started from next time.
//!
//! A file that cannot be read, fails to parse, or whose values don't validate
//! is left on disk untouched and ignored: the GUI falls back to its normal
//! startup, so a stale or hand-edited file can never keep the app from
//! launching.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cli::{Args, ExplicitArgs};

/// File name inside the user's home directory.
const FILE_NAME: &str = ".echofs.json";

/// Declares the persisted fields **once** and derives everything that has to
/// agree on that list: the form struct, the on-disk struct, the diff against
/// the defaults, and the overlay back onto a form. Adding a field here is all
/// it takes — forgetting one is no longer possible.
///
/// Each entry reads `field: Type => "clap-id", diff_fn;`. The clap id is the
/// option an explicit command-line value would come from, so [`SavedConfig::apply`]
/// can leave such a field alone.
macro_rules! persisted_fields {
    ($( $field:ident : $ty:ty => $arg:literal, $diff:ident; )*) => {
        /// The persisted subset of the GUI form, in the exact shape the widgets
        /// use (strings stay strings so a saved value round-trips into the same
        /// field). The WebDAV password is intentionally absent — see the module
        /// docs.
        #[derive(Debug, Clone, PartialEq)]
        pub struct FormValues {
            $( pub $field: $ty, )*
        }

        /// The on-disk shape: every field is optional and omitted when it
        /// matches the default, so the file only ever records what the user
        /// changed — except the served folder, which is always written as a
        /// complete path. Unknown keys are ignored on load, which keeps a file
        /// written by a newer build usable.
        #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct SavedConfig {
            $(
                #[serde(skip_serializing_if = "Option::is_none")]
                pub $field: Option<$ty>,
            )*
        }

        impl SavedConfig {
            /// The values of `current` that differ from `defaults`; everything else
            /// stays `None` and is left out of the file. The served folder is
            /// always recorded (see [`diff_root`]).
            pub fn diff(current: &FormValues, defaults: &FormValues) -> Self {
                SavedConfig {
                    $( $field: $diff(&current.$field, &defaults.$field), )*
                }
            }

            /// Overlay the saved values onto `form`; absent keys keep `form`'s value.
            ///
            /// Precedence is explicit CLI option > saved value > default, so a
            /// field whose option was typed on the command line is left alone.
            /// The password is never saved, so an explicit `--webdav-pass` is
            /// untouched by design.
            pub fn apply(&self, form: &mut FormValues, explicit: &ExplicitArgs) {
                $(
                    if !explicit.contains($arg)
                        && let Some(v) = &self.$field
                    {
                        form.$field = v.clone();
                    }
                )*
            }
        }
    };
}

persisted_fields! {
    root: String => "root", diff_root;
    bind: String => "bind", diff_text;
    port: String => "port", diff_text;
    // Both the port field and the "random port" checkbox come from --port, so
    // one explicit option pins both.
    random_port: bool => "port", diff_flag;
    show_hidden: bool => "show_hidden", diff_flag;
    max_depth: String => "max_depth", diff_text;
    speed_limit: String => "speed_limit", diff_text;
    webdav: bool => "no_webdav", diff_flag;
    webdav_user: String => "webdav_user", diff_text;
    webui_auth: bool => "webui_auth", diff_flag;
    open_browser: bool => "open", diff_flag;
}

impl FormValues {
    /// Pre-fill values from parsed CLI arguments, mirroring what the GUI form
    /// shows on a fresh start.
    pub fn from_args(args: &Args) -> Self {
        // Resolve root for display but fall back to the raw string if it
        // doesn't canonicalize yet.
        let root = std::fs::canonicalize(&args.root)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| args.root.clone());

        let max_depth = if args.max_depth < 0 {
            String::new() // empty = unlimited
        } else {
            args.max_depth.to_string()
        };

        FormValues {
            root,
            bind: args.bind.clone(),
            port: args.port.to_string(),
            // --port 0 means OS-assigned, so reflect that in the checkbox.
            random_port: args.port == 0,
            show_hidden: args.show_hidden,
            max_depth,
            speed_limit: args.speed_limit.clone().unwrap_or_default(),
            webdav: !args.no_webdav,
            webdav_user: args.webdav_user.clone().unwrap_or_default(),
            webui_auth: args.webui_auth,
            open_browser: args.open,
        }
    }

    /// The values a form shows when nothing has been changed. Derived from
    /// clap's own defaults so the two can't drift apart.
    pub fn defaults() -> Self {
        use clap::Parser as _;
        Self::from_args(&Args::parse_from(["echofs"]))
    }
}

fn diff_text(current: &String, default: &String) -> Option<String> {
    (current != default).then(|| current.clone())
}

fn diff_flag(current: &bool, default: &bool) -> Option<bool> {
    (current != default).then_some(*current)
}

/// The served folder is always recorded, as a complete path — including when it
/// happens to be the directory the app was started from. Remembering the
/// configuration means "come back to this folder", and a bare "." (or any
/// relative path) would resolve against wherever the app is started from next
/// time. Canonicalized when possible, so symlinks and relative spellings are
/// pinned down too.
fn diff_root(current: &String, _default: &String) -> Option<String> {
    Some(
        std::fs::canonicalize(current)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| current.clone()),
    )
}

/// The temp file a write goes through: a sibling of the target, unique per
/// process so two instances started at once can't truncate each other's
/// half-written file.
fn temp_sibling(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    path.with_file_name(name)
}

/// The config path, or None when the home directory can't be determined
/// (persistence is then simply unavailable).
pub fn path() -> Option<PathBuf> {
    home_dir().map(|dir| dir.join(FILE_NAME))
}

fn home_dir() -> Option<PathBuf> {
    let candidates: &[&str] = if cfg!(windows) {
        &["USERPROFILE", "HOME"]
    } else {
        &["HOME", "USERPROFILE"]
    };
    candidates.iter().find_map(|key| {
        std::env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    })
}

/// Read the saved config. Ok(None) when there is no file (or no home
/// directory); Err when a file exists but can't be read or parsed — callers
/// ignore the error and keep the file.
pub fn load() -> Result<Option<SavedConfig>, String> {
    let Some(path) = path() else {
        return Ok(None);
    };
    load_from(&path)
}

pub fn load_from(path: &Path) -> Result<Option<SavedConfig>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Write the config to the user's home directory, replacing any existing file.
pub fn save(config: &SavedConfig) -> Result<(), String> {
    let path = path().ok_or_else(|| "home directory not found".to_string())?;
    save_to(&path, config)
}

/// Write via a temp file + rename so a crash mid-write can't leave a
/// half-written config behind. The file is created owner-only (0600) on Unix:
/// it can hold a WebDAV username and a bind address.
pub fn save_to(path: &Path, config: &SavedConfig) -> Result<(), String> {
    let json = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    let tmp = temp_sibling(path);

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let write = || -> std::io::Result<()> {
        let mut file = options.open(&tmp)?;
        file.write_all(json.as_bytes())?;
        // A stale temp file from an earlier run may carry wider permissions
        // than the mode above, which only applies at creation.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        // Flush before renaming: without this the rename can be durable while
        // the contents are not, leaving an empty config after a power loss.
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    };

    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// Delete the config file. A missing file is not an error.
pub fn remove() -> Result<(), String> {
    let Some(path) = path() else {
        return Ok(());
    };
    remove_at(&path)
}

pub fn remove_at(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every persisted field, with the JSON key it is stored under. Kept next to
    /// the macro invocation on purpose: a field added to `persisted_fields!`
    /// without a key here fails this test instead of silently never being saved.
    const PERSISTED_KEYS: &[&str] = &[
        "root",
        "bind",
        "port",
        "random_port",
        "show_hidden",
        "max_depth",
        "speed_limit",
        "webdav",
        "webdav_user",
        "webui_auth",
        "open_browser",
    ];

    /// A form in which every field differs from its default.
    fn fully_changed_form(root: String) -> FormValues {
        FormValues {
            root,
            bind: "127.0.0.1".to_string(),
            port: "9000".to_string(),
            random_port: true,
            show_hidden: true,
            max_depth: "3".to_string(),
            speed_limit: "1m".to_string(),
            webdav: false,
            webdav_user: "alice".to_string(),
            webui_auth: true,
            open_browser: true,
        }
    }

    #[test]
    fn every_field_is_persisted_when_it_differs_from_the_default() {
        let dir = tempfile::tempdir().expect("temp dir");
        let defaults = FormValues::defaults();
        let current = fully_changed_form(dir.path().display().to_string());
        let saved = SavedConfig::diff(&current, &defaults);

        let json = serde_json::to_value(&saved).expect("serialize");
        let object = json.as_object().expect("object");

        for key in PERSISTED_KEYS {
            assert!(object.contains_key(*key), "field {key} is not persisted");
        }
        // And nothing beyond the declared list.
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut expected = PERSISTED_KEYS.to_vec();
        expected.sort_unstable();
        assert_eq!(keys, expected);
    }

    #[test]
    fn every_field_round_trips_through_the_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let defaults = FormValues::defaults();
        // Root is stored canonically, so start from the canonical spelling.
        let root = std::fs::canonicalize(dir.path()).unwrap().display().to_string();
        let current = fully_changed_form(root);
        let saved = SavedConfig::diff(&current, &defaults);

        let path = dir.path().join(FILE_NAME);
        save_to(&path, &saved).expect("save");

        let mut restored = defaults.clone();
        load_from(&path)
            .expect("load")
            .expect("some")
            .apply(&mut restored, &no_explicit_args());

        assert_eq!(restored, current);
    }

    #[test]
    fn an_unchanged_form_records_only_the_root() {
        let defaults = FormValues::defaults();
        let saved = SavedConfig::diff(&defaults, &defaults);

        // Nothing but the served folder, which is always written so a
        // remembered configuration points at a concrete directory.
        assert_eq!(
            saved,
            SavedConfig {
                root: Some(std::fs::canonicalize(&defaults.root).unwrap().display().to_string()),
                ..Default::default()
            }
        );
    }

    #[test]
    fn only_changed_fields_are_recorded() {
        let defaults = FormValues::defaults();
        let mut current = defaults.clone();
        current.port = "9000".to_string();
        current.show_hidden = true;

        let saved = SavedConfig::diff(&current, &defaults);
        assert_eq!(saved.port.as_deref(), Some("9000"));
        assert_eq!(saved.show_hidden, Some(true));
        assert_eq!(saved.bind, None);
        assert_eq!(saved.webdav, None);

        let json = serde_json::to_string(&saved).unwrap();
        assert!(json.contains("port"));
        assert!(!json.contains("bind"));
    }

    #[test]
    fn the_default_root_is_still_recorded_as_a_complete_path() {
        let defaults = FormValues::defaults();
        let saved = SavedConfig::diff(&defaults, &defaults);

        let expected = std::fs::canonicalize(&defaults.root).unwrap();
        assert_eq!(
            saved.root.as_deref(),
            Some(expected.display().to_string().as_str())
        );
    }

    #[test]
    fn root_is_recorded_resolved_whatever_the_spelling() {
        let defaults = FormValues::defaults();
        let mut current = defaults.clone();
        current.root = ".".to_string(); // same directory, relative spelling

        let expected = std::fs::canonicalize(".").unwrap();
        assert_eq!(
            SavedConfig::diff(&current, &defaults).root.as_deref(),
            Some(expected.display().to_string().as_str())
        );

        let dir = tempfile::tempdir().expect("temp dir");
        current.root = dir.path().display().to_string();
        let expected = std::fs::canonicalize(dir.path()).unwrap();
        assert_eq!(
            SavedConfig::diff(&current, &defaults).root.as_deref(),
            Some(expected.display().to_string().as_str())
        );
    }

    #[test]
    fn an_unresolvable_root_is_recorded_verbatim() {
        let defaults = FormValues::defaults();
        let mut current = defaults.clone();
        current.root = "definitely/not/a/directory".to_string();

        // The GUI refuses to start on such a root anyway; recording it as
        // typed keeps the file honest instead of dropping the field.
        assert_eq!(
            SavedConfig::diff(&current, &defaults).root.as_deref(),
            Some("definitely/not/a/directory")
        );
    }

    /// The options clap reports as typed for the given command line.
    fn explicit(extra: &[&str]) -> ExplicitArgs {
        use clap::CommandFactory as _;

        let mut argv = vec!["echofs"];
        argv.extend_from_slice(extra);
        let matches = Args::command().get_matches_from(argv);
        ExplicitArgs::from_matches(&matches)
    }

    /// No options typed on the command line: the file wins over the defaults.
    fn no_explicit_args() -> ExplicitArgs {
        explicit(&[])
    }

    #[test]
    fn apply_only_overrides_present_fields() {
        let defaults = FormValues::defaults();
        let saved = SavedConfig {
            port: Some("9000".to_string()),
            webdav: Some(false),
            ..Default::default()
        };

        let mut form = defaults.clone();
        saved.apply(&mut form, &no_explicit_args());
        assert_eq!(form.port, "9000");
        assert!(!form.webdav);
        assert_eq!(form.bind, defaults.bind);
        assert_eq!(form.root, defaults.root);
    }

    #[test]
    fn explicit_options_beat_the_saved_values() {
        let defaults = FormValues::defaults();
        let saved = SavedConfig {
            port: Some("9000".to_string()),
            random_port: Some(true),
            bind: Some("10.0.0.1".to_string()),
            show_hidden: Some(true),
            webdav: Some(false),
            webdav_user: Some("alice".to_string()),
            webui_auth: Some(true),
            open_browser: Some(true),
            max_depth: Some("3".to_string()),
            speed_limit: Some("1m".to_string()),
            root: Some("/saved".to_string()),
        };

        let mut form = defaults.clone();
        form.port = "7000".to_string();
        form.bind = "127.0.0.1".to_string();
        saved.apply(
            &mut form,
            &explicit(&["--port", "7000", "--bind", "127.0.0.1", "--no-webdav"]),
        );

        // Explicitly typed options keep the command-line value.
        assert_eq!(form.port, "7000");
        assert!(!form.random_port);
        assert_eq!(form.bind, "127.0.0.1");
        assert!(form.webdav);
        // Everything else still comes from the file.
        assert!(form.show_hidden);
        assert_eq!(form.webdav_user, "alice");
        assert!(form.webui_auth);
        assert!(form.open_browser);
        assert_eq!(form.max_depth, "3");
        assert_eq!(form.speed_limit, "1m");
        assert_eq!(form.root, "/saved");
    }

    #[test]
    fn an_explicit_port_also_pins_the_random_port_checkbox() {
        let defaults = FormValues::defaults();
        let saved = SavedConfig {
            port: Some("9000".to_string()),
            random_port: Some(true),
            ..Default::default()
        };

        let mut form = defaults.clone();
        saved.apply(&mut form, &explicit(&["--port", "8080"]));
        assert_eq!(form.port, defaults.port);
        assert!(!form.random_port);
    }

    #[test]
    fn diff_then_apply_round_trips() {
        let dir = tempfile::tempdir().expect("temp dir");
        let defaults = FormValues::defaults();
        let mut current = defaults.clone();
        current.root = dir.path().display().to_string();
        current.bind = "127.0.0.1".to_string();
        current.random_port = true;
        current.max_depth = "3".to_string();
        current.speed_limit = "1m".to_string();
        current.webdav_user = "alice".to_string();
        current.webui_auth = true;
        current.open_browser = true;

        let mut restored = defaults.clone();
        SavedConfig::diff(&current, &defaults).apply(&mut restored, &no_explicit_args());

        // Root round-trips through its canonical form, which is what gets
        // written; compare against that rather than the raw input spelling.
        let expected_root = std::fs::canonicalize(dir.path()).unwrap().display().to_string();
        assert_eq!(restored.root, expected_root);
        restored.root = current.root.clone();
        assert_eq!(restored, current);
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        let saved = SavedConfig {
            port: Some("9000".to_string()),
            show_hidden: Some(true),
            ..Default::default()
        };

        save_to(&path, &saved).expect("save");
        assert_eq!(load_from(&path).expect("load"), Some(saved));
    }

    /// Names of the entries in dir, sorted.
    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("read_dir")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn save_replaces_an_existing_file_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "{}").unwrap();

        save_to(
            &path,
            &SavedConfig {
                port: Some("1".into()),
                ..Default::default()
            },
        )
        .expect("save");

        assert_eq!(load_from(&path).unwrap().unwrap().port.as_deref(), Some("1"));
        // The rename consumed the temp file: only the config remains.
        assert_eq!(entries(dir.path()), vec![FILE_NAME.to_string()]);
    }

    #[test]
    fn a_failed_write_leaves_no_temp_file_behind() {
        let dir = tempfile::tempdir().expect("temp dir");
        // A directory can never be replaced by a rename of a file.
        let target = dir.path().join(FILE_NAME);
        std::fs::create_dir(&target).unwrap();

        assert!(save_to(&target, &SavedConfig::default()).is_err());
        assert_eq!(entries(dir.path()), vec![FILE_NAME.to_string()]);
    }

    #[test]
    fn the_temp_file_is_unique_per_process() {
        let path = Path::new("/tmp").join(FILE_NAME);
        let tmp = temp_sibling(&path);

        assert_eq!(tmp.parent(), path.parent());
        let name = tmp.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with(FILE_NAME), "{name}");
        assert!(name.ends_with(".tmp"), "{name}");
        assert!(name.contains(&std::process::id().to_string()), "{name}");
    }

    #[cfg(unix)]
    #[test]
    fn saved_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        save_to(&path, &SavedConfig::default()).expect("save");

        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn missing_file_loads_as_none_and_removes_cleanly() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);

        assert_eq!(load_from(&path).expect("load"), None);
        remove_at(&path).expect("remove");
    }

    #[test]
    fn unparsable_file_is_an_error_and_is_left_on_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "{ not json").unwrap();

        assert!(load_from(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
    }

    #[test]
    fn wrong_field_type_is_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, r#"{"port": 9000}"#).unwrap();

        assert!(load_from(&path).is_err());
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, r#"{"port": "9000", "from_the_future": 1}"#).unwrap();

        let loaded = load_from(&path).expect("load").expect("some");
        assert_eq!(loaded.port.as_deref(), Some("9000"));
    }

    #[test]
    fn path_is_the_config_file_in_the_home_directory() {
        // Skipped in an environment with no home directory at all; the
        // function must then report None rather than guessing.
        let Some(home) = home_dir() else {
            assert_eq!(path(), None);
            return;
        };
        assert_eq!(path(), Some(home.join(FILE_NAME)));
    }

    #[test]
    fn remove_deletes_the_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(FILE_NAME);
        save_to(&path, &SavedConfig::default()).expect("save");

        remove_at(&path).expect("remove");
        assert!(!path.exists());
    }
}
