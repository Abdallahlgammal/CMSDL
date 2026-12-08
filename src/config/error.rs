use std::path::PathBuf;

use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error("failed to read user input: {0}")]
    Input(#[from] dialoguer::Error),

    #[error(
        "config file {} is invalid: {source}. Fix it or delete it to set up again",
        path.display()
    )]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },

    #[error(
        "config file {} could not be updated because it is invalid: {source}. Fix it or delete it to set up again",
        path.display()
    )]
    Edit {
        path: PathBuf,
        #[source]
        source: toml_edit::TomlError,
    },

    #[error("failed to read config file {}: {source}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to write config file {}: {source}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to determine the current directory: {0}")]
    CurrentDir(#[source] std::io::Error),

    #[error("invalid path")]
    InvalidPath,

    #[error(
        "{what} is missing in {}; add it there or pass {flag} (cannot prompt: input is not a terminal)",
        path.display()
    )]
    Missing {
        what: &'static str,
        flag: &'static str,
        path: PathBuf,
    },

    #[error(
        "Password must be at least 8 characters long. The password given with -p is too short."
    )]
    ShortPasswordFlag,

    #[error(
        "Password must be at least 8 characters long. The password in {} is too short; fix it there or pass -p",
        path.display()
    )]
    ShortPasswordFile { path: PathBuf },

    #[error("Password must be at least 8 characters long.")]
    ShortPasswordPrompt,

    #[error(
        "username '{username}' differs from the one in {} but no password was given; pass -p with the password for '{username}' (cannot prompt: input is not a terminal)",
        path.display()
    )]
    NewUserNeedsPassword { username: String, path: PathBuf },

    #[error("the save path {origin} is empty; give a folder to download into")]
    EmptySavePath { origin: String },
}
