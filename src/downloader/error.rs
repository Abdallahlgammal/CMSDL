use std::path::PathBuf;

use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error("error parsing progress bar template: {0}")]
    StyleTemplate(#[from] indicatif::style::TemplateError),

    #[error("download engine error: {0}")]
    CurlMulti(#[from] curl::MultiError),

    #[error("download error: {0}")]
    Curl(#[from] curl::Error),

    #[error("file error: {0}")]
    File(#[from] std::io::Error),

    #[error("{what} {}: {source}", path.display())]
    At {
        what: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error(
        "{} is a file, not a folder; choose a folder to save downloads to (--path or save_path in config.toml)",
        .0.display()
    )]
    NotAFolder(PathBuf),

    #[error(
        "another cms_dl run is already downloading into {0}; wait for it to finish"
    )]
    Locked(PathBuf),
}
