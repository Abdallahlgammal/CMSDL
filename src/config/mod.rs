//! Configuration handling.
//!
//! Settings live in `./config.toml` (or the file given with `--config <PATH>`).
//! CLI flags are merged on top of the existing file and only missing values are prompted for.
//!
//! [`Config::resolve`] never writes. Once the caller knows the settings work (the login
//! succeeded), it calls [`Config::save_if_changed`], which updates only the changed values
//! in place, keeping comments, formatting and unknown keys.

use dialoguer::{Input, Password, theme::ColorfulTheme};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
};

use super::utils::is_valid_path;

mod error;
pub use error::Error;

#[cfg(test)]
mod tests;

/// Default config file, relative to the current directory.
pub const CONFIG_FILE: &str = "config.toml";

/// Minimum password length, in characters.
const MIN_PASSWORD_LEN: usize = 8;

#[derive(Clone)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

/// Never prints the password, even in debug output.
impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("username", &self.username)
            .field("password", &"<hidden>")
            .finish()
    }
}

/// Describes a TOML error by line, column and message only. The library's own
/// message quotes the offending line, and a type error quotes the value, either of
/// which may be the password.
fn toml_problem(text: &str, message: &str, span: Option<std::ops::Range<usize>>) -> String {
    let message = message.trim().trim_end_matches('.');
    let Some(span) = span else {
        // Without a position the message can't be checked against the password line,
        // so only messages that never quote a value are passed on.
        return if message.starts_with("duplicate key") || message.starts_with("missing field") {
            message.to_string()
        } else {
            "a value could not be read".to_string()
        };
    };
    let start = span.start.min(text.len());
    let before = &text[..text.floor_char_boundary(start)];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    let line_text = text.lines().nth(line - 1).unwrap_or("");
    if line_text.to_ascii_lowercase().contains("password") {
        if message.starts_with("duplicate key") {
            format!("line {line}: {message}; give the password only once")
        } else {
            // Never pass on the message here: "invalid type: integer `20031205`"
            // would print the password.
            format!(
                "line {line}, the password line could not be read; write it as text in double quotes, like password = \"...\""
            )
        }
    } else {
        format!("line {line}, column {column}: {message}")
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct DownloadOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrency: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_file_size: Option<usize>,
    pub save_path: PathBuf,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
pub struct GeneralOptions {
    pub interactive_filtering: bool,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub general_options: GeneralOptions,
    pub credentials: Credentials,
    pub download_options: DownloadOptions,
    /// The config file these settings were loaded from and will be saved to.
    pub path: PathBuf,
    /// Values that differ from the file and are written by `save_if_changed`.
    pending: Option<Pending>,
}

/// Values given on the command line. `None` means "not given".
#[derive(Debug, Clone, Default)]
pub struct CliOverrides {
    pub config_path: Option<PathBuf>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub save_path: Option<PathBuf>,
}

/// Changes to write back to the config file.
#[derive(Debug, Clone, Default, PartialEq)]
struct Pending {
    new_file: bool,
    username: Option<String>,
    password: Option<String>,
    save_path: Option<PathBuf>,
}

// ---------------------------------------------------------------------------
// On-disk representation: every field optional so partial files still load
// and missing values can be detected and prompted for.
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
struct FileCredentials {
    username: Option<String>,
    password: Option<String>,
}

#[derive(Debug, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
struct FileDownloadOptions {
    max_concurrency: Option<usize>,
    max_file_size: Option<usize>,
    save_path: Option<PathBuf>,
}

#[derive(Debug, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
struct ConfigFile {
    general_options: GeneralOptions,
    credentials: FileCredentials,
    download_options: FileDownloadOptions,
}

/// Every setting the program understands, as `(section, keys)`.
const KNOWN_KEYS: &[(&str, &[&str])] = &[
    ("general_options", &["interactive_filtering"]),
    ("credentials", &["username", "password"]),
    (
        "download_options",
        &["max_concurrency", "max_file_size", "save_path"],
    ),
];

/// Dotted names of settings in `table` that the program does not know about.
fn unknown_keys(table: &toml::Table) -> Vec<String> {
    let mut unknown = Vec::new();
    for (section, value) in table {
        match KNOWN_KEYS.iter().find(|(name, _)| name == section) {
            None => unknown.push(section.clone()),
            Some((_, keys)) => {
                if let Some(inner) = value.as_table() {
                    for key in inner.keys() {
                        if !keys.contains(&key.as_str()) {
                            unknown.push(format!("{section}.{key}"));
                        }
                    }
                }
            }
        }
    }
    unknown
}

impl ConfigFile {
    fn read(path: &Path) -> Result<Self, Error> {
        let content = fs::read_to_string(path).map_err(|source| Error::Read {
            path: path.to_path_buf(),
            source,
        })?;
        let content = content.strip_prefix('\u{feff}').unwrap_or(&content);
        let parse_err = |e: toml::de::Error| Error::Parse {
            path: path.to_path_buf(),
            detail: toml_problem(content, e.message(), e.span()),
        };
        let table: toml::Table = toml::from_str(content).map_err(parse_err)?;
        for key in unknown_keys(&table) {
            eprintln!(
                "warning: unknown setting '{key}' in {} is ignored",
                path.display()
            );
        }
        toml::from_str(content).map_err(parse_err)
    }
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// Set `section.key = value` in `doc`, creating the section if needed and keeping the
/// existing value's surrounding comments/whitespace.
fn set_value(doc: &mut toml_edit::DocumentMut, section: &str, key: &str, value: &str) {
    let item = doc.entry(section).or_insert_with(toml_edit::table);
    if item.as_table_like().is_none() {
        *item = toml_edit::table();
    }
    let table = item.as_table_like_mut().expect("just made a table");
    let mut new_value = toml_edit::Value::from(value);
    if let Some(old) = table.get(key).and_then(toml_edit::Item::as_value) {
        *new_value.decor_mut() = old.decor().clone();
    }
    table.insert(key, toml_edit::Item::Value(new_value));
}

/// Apply `pending` to `existing` (the current file content, if any) and return the new text.
fn render(path: &Path, existing: Option<&str>, pending: &Pending) -> Result<String, Error> {
    // Keep the file's byte-order mark and line endings as they were.
    let bom = existing.is_some_and(|t| t.starts_with('\u{feff}'));
    // Only a file that uses Windows line endings throughout is converted back; in a
    // mixed file a blanket conversion would also change newlines inside values.
    let crlf = existing.is_some_and(|t| {
        t.contains("\r\n") && t.matches('\n').count() == t.matches("\r\n").count()
    });
    let existing = existing.map(|t| t.strip_prefix('\u{feff}').unwrap_or(t));
    let mut doc: toml_edit::DocumentMut = match existing {
        Some(text) => text
            .parse()
            .map_err(|e: toml_edit::TomlError| Error::Edit {
                path: path.to_path_buf(),
                detail: toml_problem(text, e.message(), e.span()),
            })?,
        None => toml_edit::DocumentMut::new(),
    };

    if pending.new_file && !doc.contains_key("general_options") {
        let mut table = toml_edit::Table::new();
        table.insert("interactive_filtering", toml_edit::value(false));
        doc.insert("general_options", toml_edit::Item::Table(table));
    }
    if let Some(username) = &pending.username {
        set_value(&mut doc, "credentials", "username", username);
    }
    if let Some(password) = &pending.password {
        set_value(&mut doc, "credentials", "password", password);
    }
    if let Some(save_path) = &pending.save_path {
        let save_path = save_path.to_str().ok_or(Error::InvalidPath)?;
        set_value(&mut doc, "download_options", "save_path", save_path);
    }
    let mut out = doc.to_string();
    if crlf {
        out = out.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    if bom {
        out.insert(0, '\u{feff}');
    }
    Ok(out)
}

/// Write `content` to `path` atomically (temp file in the same folder, then rename).
/// On Unix the file is only readable by the owner, since it holds the password.
/// A symbolic link is followed, so the file it points to is updated, and on Windows
/// an existing file keeps its permissions.
fn write_atomic(path: &Path, content: &str) -> Result<(), Error> {
    let write_err = |source| Error::Write {
        path: path.to_path_buf(),
        source,
    };
    let resolved = if path.exists() {
        fs::canonicalize(path).map_err(write_err)?
    } else {
        path.to_path_buf()
    };
    let path = resolved.as_path();
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&parent).map_err(write_err)?;

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| CONFIG_FILE.to_string());
    let tmp = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));

    let result = (|| -> std::io::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        #[cfg(unix)]
        {
            // `mode` is ignored if a stale temp file already existed.
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        replace_file(&tmp, path)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(write_err)
}

/// Move `tmp` over `path`. On Windows an existing file is replaced with ReplaceFileW,
/// which keeps that file's permissions (a plain rename would give it the folder's
/// default permissions instead).
fn replace_file(tmp: &Path, path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    if path.exists() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
        };
        let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain(Some(0)).collect() };
        let (target, source) = (wide(path), wide(tmp));
        // SAFETY: both strings are NUL-terminated and outlive the call; the optional
        // pointers are null as the API allows.
        let ok = unsafe {
            ReplaceFileW(
                target.as_ptr(),
                source.as_ptr(),
                std::ptr::null(),
                REPLACEFILE_IGNORE_MERGE_ERRORS,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        return if ok != 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        };
    }
    fs::rename(tmp, path)
}

/// A folder typed or pasted at the prompt, without the quotes Explorer's
/// "Copy as path" adds and without surrounding spaces.
fn clean_prompted_path(input: &str) -> &str {
    let trimmed = input.trim();
    trimmed
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|t| t.strip_suffix('\''))
        })
        .unwrap_or(trimmed)
        .trim()
}

// ---------------------------------------------------------------------------
// Interactive prompts (abstracted so tests never block on stdin)
// ---------------------------------------------------------------------------

trait Prompter {
    /// Whether prompting is possible at all (stdin and stderr, where the prompts are
    /// drawn, are terminals).
    fn interactive(&self) -> bool;
    fn username(&self) -> Result<String, Error>;
    fn password(&self) -> Result<String, Error>;
    fn save_path(&self) -> Result<PathBuf, Error>;
}

struct TerminalPrompter;

impl Prompter for TerminalPrompter {
    fn interactive(&self) -> bool {
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
    }

    fn username(&self) -> Result<String, Error> {
        Ok(Input::with_theme(&ColorfulTheme::default())
            .with_prompt("Username")
            .validate_with(|input: &String| -> Result<(), &str> {
                if input.trim().is_empty() {
                    Err("Username must not be empty.")
                } else {
                    Ok(())
                }
            })
            .interact_text()?)
    }

    fn password(&self) -> Result<String, Error> {
        Ok(Password::with_theme(&ColorfulTheme::default())
            .with_prompt("Password")
            .validate_with(|input: &String| -> Result<(), &str> {
                if password_ok(input) {
                    Ok(())
                } else {
                    Err("Password must be at least 8 characters long.")
                }
            })
            .interact()?)
    }

    fn save_path(&self) -> Result<PathBuf, Error> {
        Ok(Input::with_theme(&ColorfulTheme::default())
            .with_prompt("Save Downloads To")
            .validate_with(|input: &String| -> Result<(), Error> {
                let input = clean_prompted_path(input);
                if !input.is_empty() && is_valid_path(input) {
                    Ok(())
                } else {
                    Err(Error::InvalidPath)
                }
            })
            .interact_text()
            .map(|input| PathBuf::from(clean_prompted_path(&input)))?)
    }
}

fn password_ok(password: &str) -> bool {
    password.chars().count() >= MIN_PASSWORD_LEN
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.filter(|v| !v.trim().is_empty())
}

fn is_blank(path: &Path) -> bool {
    path.as_os_str().to_string_lossy().trim().is_empty()
}

// ---------------------------------------------------------------------------
// Resolution
// ---------------------------------------------------------------------------

impl Config {
    /// Load the existing config file (if any), apply the CLI flags that were given on
    /// top and prompt for values that are still missing. Nothing is written; call
    /// [`Config::save_if_changed`] once the settings are known to work.
    pub fn resolve(overrides: CliOverrides) -> Result<Config, Error> {
        resolve_with(&TerminalPrompter, overrides)
    }

    /// Write the values that differ from the config file (or create it). Only changed
    /// values are updated; comments, formatting and unknown keys are kept.
    /// Returns whether the file was written.
    pub fn save_if_changed(&self) -> Result<bool, Error> {
        let Some(pending) = &self.pending else {
            return Ok(false);
        };
        let existing = if self.path.exists() {
            Some(
                fs::read_to_string(&self.path).map_err(|source| Error::Read {
                    path: self.path.clone(),
                    source,
                })?,
            )
        } else {
            None
        };
        let content = render(&self.path, existing.as_deref(), pending)?;
        write_atomic(&self.path, &content)?;
        Ok(true)
    }
}

/// Require a terminal for prompting, else fail with `missing`.
fn ensure_interactive(
    prompter: &dyn Prompter,
    missing: impl FnOnce() -> Error,
) -> Result<(), Error> {
    if prompter.interactive() {
        Ok(())
    } else {
        Err(missing())
    }
}

fn prompt_password(prompter: &dyn Prompter) -> Result<String, Error> {
    let password = prompter.password()?;
    if password_ok(&password) {
        Ok(password)
    } else {
        Err(Error::ShortPasswordPrompt)
    }
}

fn resolve_with(prompter: &dyn Prompter, overrides: CliOverrides) -> Result<Config, Error> {
    let cwd = std::env::current_dir().map_err(Error::CurrentDir)?;
    // Absolute, so messages say exactly which file is meant (a scheduled task may
    // run in a folder you didn't expect).
    let path = cwd.join(
        overrides
            .config_path
            .clone()
            .unwrap_or_else(|| PathBuf::from(CONFIG_FILE)),
    );

    let exists = path.exists();
    let file = if exists {
        ConfigFile::read(&path)?
    } else {
        if prompter.interactive() {
            eprintln!(
                "No config file at {} yet; please enter your settings.",
                path.display()
            );
        }
        ConfigFile::default()
    };

    let config_dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => cwd.join(p),
        _ => cwd.clone(),
    };

    let missing = |what: &'static str, flag: &'static str| Error::Missing {
        what,
        flag,
        path: path.clone(),
    };
    let mut pending = Pending {
        new_file: !exists,
        ..Default::default()
    };

    // --- username -------------------------------------------------------
    let file_username = non_empty(file.credentials.username.as_deref()).map(str::trim);
    let flag_username = non_empty(overrides.username.as_deref()).map(str::trim);
    let username = match (flag_username, file_username) {
        (Some(flag), _) => flag.to_string(),
        (None, Some(stored)) => stored.to_string(),
        (None, None) => {
            ensure_interactive(prompter, || missing("username", "-u"))?;
            prompter.username()?.trim().to_string()
        }
    };
    let username_changed = file_username.is_some_and(|stored| stored != username);
    if file_username != Some(username.as_str()) {
        pending.username = Some(username.clone());
    }

    // --- password -------------------------------------------------------
    let file_password = non_empty(file.credentials.password.as_deref());
    let password = if let Some(flag) = overrides.password.as_deref() {
        if !password_ok(flag) {
            return Err(Error::ShortPasswordFlag);
        }
        flag.to_string()
    } else if username_changed {
        // Never pair the stored password with a different account.
        ensure_interactive(prompter, || Error::NewUserNeedsPassword {
            username: username.clone(),
            path: path.clone(),
        })?;
        eprintln!("Enter the password for '{username}'.");
        prompt_password(prompter)?
    } else {
        match file_password {
            Some(stored) if password_ok(stored) => stored.to_string(),
            Some(_) => {
                ensure_interactive(prompter, || Error::ShortPasswordFile { path: path.clone() })?;
                eprintln!(
                    "The password in {} is shorter than {MIN_PASSWORD_LEN} characters; please enter it again.",
                    path.display()
                );
                prompt_password(prompter)?
            }
            None => {
                ensure_interactive(prompter, || missing("password", "-p"))?;
                prompt_password(prompter)?
            }
        }
    };
    if file_password != Some(password.as_str()) {
        pending.password = Some(password.clone());
    }

    // --- save path ------------------------------------------------------
    // A relative path in the file is relative to the config file's folder.
    let file_save_path = file
        .download_options
        .save_path
        .as_deref()
        .filter(|p| !is_blank(p))
        .map(|p| config_dir.join(p));
    let new_save_path = match overrides.save_path {
        Some(flag) => {
            if is_blank(&flag) {
                return Err(Error::EmptySavePath {
                    origin: "given with --path".into(),
                });
            }
            Some(cwd.join(flag))
        }
        None if file_save_path.is_some() => None,
        None => {
            ensure_interactive(prompter, || missing("save path", "--path"))?;
            let prompted = prompter.save_path()?;
            if is_blank(&prompted) {
                return Err(Error::EmptySavePath {
                    origin: "entered at the prompt".into(),
                });
            }
            Some(cwd.join(prompted))
        }
    };
    let save_path = match new_save_path {
        Some(new) => {
            if file_save_path.as_ref() != Some(&new) {
                pending.save_path = Some(new.clone());
            }
            new
        }
        None => file_save_path.expect("checked above"),
    };

    let changed = pending != Pending::default();
    Ok(Config {
        general_options: file.general_options,
        credentials: Credentials { username, password },
        download_options: DownloadOptions {
            max_concurrency: file.download_options.max_concurrency,
            max_file_size: file.download_options.max_file_size,
            save_path,
        },
        path,
        pending: changed.then_some(pending),
    })
}
