use std::path::PathBuf;

use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error("failed to read user input: {0}")]
    Input(#[from] dialoguer::Error),

    // `detail` never quotes the file's text: the broken line may be the password.
    #[error(
        "config file {} is invalid ({detail}). Fix it or delete it to set up again",
        path.display()
    )]
    Parse { path: PathBuf, detail: String },

    #[error(
        "config file {} could not be updated because it is invalid ({detail}). Fix it or delete it to set up again",
        path.display()
    )]
    Edit { path: PathBuf, detail: String },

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

    #[error("enter a folder to save downloads to")]
    InvalidPath,

    #[error(
        "{what} is missing in {}; add it there or pass {flag} (cannot prompt: input or error output is not a terminal)",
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
        "username '{username}' differs from the one in {} but no password was given; pass -p with the password for '{username}' (cannot prompt: input or error output is not a terminal)",
        path.display()
    )]
    NewUserNeedsPassword { username: String, path: PathBuf },

    #[error("the save path {origin} is empty; give a folder to download into")]
    EmptySavePath { origin: String },
}
