use super::*;
use tempfile::TempDir;

/// Prompter returning canned answers; `None` means the test must not prompt.
#[derive(Default)]
struct FakePrompter {
    /// Simulate stdin not being a terminal.
    non_interactive: bool,
    username: Option<String>,
    password: Option<String>,
    save_path: Option<PathBuf>,
}

impl Prompter for FakePrompter {
    fn interactive(&self) -> bool {
        !self.non_interactive
    }
    fn username(&self) -> Result<String, Error> {
        Ok(self.username.clone().expect("unexpected username prompt"))
    }
    fn password(&self) -> Result<String, Error> {
        Ok(self.password.clone().expect("unexpected password prompt"))
    }
    fn save_path(&self) -> Result<PathBuf, Error> {
        Ok(self.save_path.clone().expect("unexpected save path prompt"))
    }
}

fn non_interactive() -> FakePrompter {
    FakePrompter {
        non_interactive: true,
        ..Default::default()
    }
}

const FULL: &str = r#"
# My CMS settings
[general_options]
interactive_filtering = true

[credentials]
username = "alice" # the account
password = "alicepassword"

[download_options]
max_concurrency = 7
max_file_size = 1000
save_path = "/old/path"
"#;

fn setup(content: Option<&str>) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(CONFIG_FILE);
    if let Some(content) = content {
        fs::write(&path, content).unwrap();
    }
    (dir, path)
}

fn overrides(path: &Path) -> CliOverrides {
    CliOverrides {
        config_path: Some(path.to_path_buf()),
        ..Default::default()
    }
}

/// How `p` is expected to come out after being made absolute.
fn abs(p: &str) -> PathBuf {
    std::env::current_dir().unwrap().join(p)
}

#[test]
fn flags_merge_into_existing_config() {
    let (_dir, path) = setup(Some(FULL));

    let config = resolve_with(
        &FakePrompter::default(),
        CliOverrides {
            username: Some("bob".into()),
            password: Some("bobpassword".into()),
            save_path: Some("/new/path".into()),
            ..overrides(&path)
        },
    )
    .unwrap();

    assert_eq!(config.credentials.username, "bob");
    assert_eq!(config.credentials.password, "bobpassword");
    assert_eq!(config.download_options.save_path, abs("/new/path"));
    assert!(config.general_options.interactive_filtering);
    assert_eq!(config.download_options.max_concurrency, Some(7));
    assert_eq!(config.download_options.max_file_size, Some(1000));

    assert!(config.save_if_changed().unwrap());
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.contains("interactive_filtering = true"), "{saved}");
    assert!(saved.contains("max_concurrency = 7"), "{saved}");
    assert!(saved.contains("max_file_size = 1000"), "{saved}");
    assert!(saved.contains("bobpassword"), "{saved}");
    assert!(saved.contains("new"), "{saved}");
}

#[test]
fn partial_flags_apply() {
    let (_dir, path) = setup(Some(FULL));

    let config = resolve_with(
        &FakePrompter::default(),
        CliOverrides {
            save_path: Some("/elsewhere".into()),
            ..overrides(&path)
        },
    )
    .unwrap();

    assert_eq!(config.credentials.username, "alice");
    assert_eq!(config.credentials.password, "alicepassword");
    assert_eq!(config.download_options.save_path, abs("/elsewhere"));
    config.save_if_changed().unwrap();
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.contains("elsewhere"), "{saved}");
    assert!(saved.contains("alicepassword"), "{saved}");
}

#[test]
fn existing_config_without_flags_is_unchanged() {
    let (_dir, path) = setup(Some(FULL));
    let config = resolve_with(&FakePrompter::default(), overrides(&path)).unwrap();
    assert_eq!(config.credentials.username, "alice");
    // Not rewritten when nothing changed.
    assert!(!config.save_if_changed().unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), FULL);
}

#[test]
fn same_values_as_flags_are_not_a_change() {
    let (_dir, path) = setup(Some(FULL));
    let stored = resolve_with(&FakePrompter::default(), overrides(&path))
        .unwrap()
        .download_options
        .save_path;
    let config = resolve_with(
        &FakePrompter::default(),
        CliOverrides {
            username: Some("alice".into()),
            password: Some("alicepassword".into()),
            save_path: Some(stored),
            ..overrides(&path)
        },
    )
    .unwrap();
    assert!(!config.save_if_changed().unwrap());
}

#[test]
fn resolve_does_not_write_until_saved() {
    let (_dir, path) = setup(Some(FULL));
    let config = resolve_with(
        &FakePrompter::default(),
        CliOverrides {
            password: Some("wrongpassword".into()),
            save_path: Some("/typo".into()),
            ..overrides(&path)
        },
    )
    .unwrap();
    // e.g. the login failed: the good config must be untouched.
    assert_eq!(fs::read_to_string(&path).unwrap(), FULL);

    assert!(config.save_if_changed().unwrap());
    assert!(fs::read_to_string(&path).unwrap().contains("wrongpassword"));
}

#[test]
fn new_config_is_not_created_until_saved() {
    let (_dir, path) = setup(None);
    let prompter = FakePrompter {
        username: Some("frank".into()),
        password: Some("frankpassword".into()),
        save_path: Some("/prompted".into()),
        ..Default::default()
    };

    let config = resolve_with(&prompter, overrides(&path)).unwrap();
    assert_eq!(config.credentials.username, "frank");
    assert_eq!(config.path, path);
    assert!(!path.exists());

    assert!(config.save_if_changed().unwrap());
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.contains("frank"), "{saved}");
    assert!(saved.contains("prompted"), "{saved}");
    assert!(saved.contains("interactive_filtering = false"), "{saved}");

    // Second run loads it back without prompting.
    let again = resolve_with(&non_interactive(), overrides(&path)).unwrap();
    assert_eq!(again.credentials.password, "frankpassword");
    assert_eq!(again.download_options.save_path, abs("/prompted"));
    assert!(!again.save_if_changed().unwrap());
}

#[test]
fn rewrite_keeps_comments_formatting_and_unknown_keys() {
    let content = "\
# top comment
[general_options]
interactive_filtering = true   # aligned comment
future_option = \"keep me\"

[credentials]
# who I am
username = \"alice\"   # trailing
password = \"alicepassword\"

[download_options]
max_concurency = 3
save_path = \"/old/path\"

[extra]
x = 1
";
    let (_dir, path) = setup(Some(content));
    let config = resolve_with(
        &FakePrompter::default(),
        CliOverrides {
            password: Some("newpassword".into()),
            ..overrides(&path)
        },
    )
    .unwrap();
    assert!(config.save_if_changed().unwrap());

    let saved = fs::read_to_string(&path).unwrap();
    let expected = content.replace("\"alicepassword\"", "\"newpassword\"");
    assert_eq!(saved, expected);
}

#[test]
fn missing_table_is_created_on_save() {
    let (_dir, path) = setup(Some(
        "# only creds\n[credentials]\nusername = \"gus\"\npassword = \"guspassword\"\n",
    ));
    let config = resolve_with(
        &FakePrompter::default(),
        CliOverrides {
            save_path: Some("/dl".into()),
            ..overrides(&path)
        },
    )
    .unwrap();
    config.save_if_changed().unwrap();
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.starts_with("# only creds\n"), "{saved}");
    assert!(saved.contains("[download_options]"), "{saved}");

    let again = resolve_with(&non_interactive(), overrides(&path)).unwrap();
    assert_eq!(again.download_options.save_path, abs("/dl"));
}

#[test]
fn unknown_keys_are_detected() {
    let table: toml::Table = toml::from_str(
        "[general_options]\ninteractive_filtering = true\n\
         [credentials]\nusername = \"a\"\n\
         [download_options]\nmax_concurency = 3\nsave_path = \"/x\"\n\
         [mystery]\nk = 1\n",
    )
    .unwrap();
    let mut unknown = unknown_keys(&table);
    unknown.sort();
    assert_eq!(unknown, ["download_options.max_concurency", "mystery"]);
}

#[test]
fn missing_general_options_loads() {
    let (dir, path) = setup(Some(
        "[credentials]\nusername = \"dave\"\npassword = \"davepassword\"\n\n[download_options]\nsave_path = \"x\"\n",
    ));

    let config = resolve_with(&FakePrompter::default(), overrides(&path)).unwrap();
    assert!(!config.general_options.interactive_filtering);
    assert_eq!(config.download_options.max_concurrency, None);
    assert_eq!(config.download_options.save_path, dir.path().join("x"));
}

#[test]
fn prompts_only_for_missing_values() {
    // Password missing from the file; username from the file, save path from a flag.
    let (_dir, path) = setup(Some("[credentials]\nusername = \"erin\"\n"));
    let prompter = FakePrompter {
        password: Some("prompted-pw".into()),
        ..Default::default()
    };

    let config = resolve_with(
        &prompter,
        CliOverrides {
            save_path: Some("/dl".into()),
            ..overrides(&path)
        },
    )
    .unwrap();
    assert_eq!(config.credentials.username, "erin");
    assert_eq!(config.credentials.password, "prompted-pw");
    assert_eq!(config.download_options.save_path, abs("/dl"));
}

#[test]
fn short_password_flag_is_rejected() {
    let (_dir, path) = setup(Some(FULL));
    let err = resolve_with(
        &FakePrompter::default(),
        CliOverrides {
            password: Some("short".into()),
            ..overrides(&path)
        },
    )
    .unwrap_err();
    assert!(matches!(err, Error::ShortPasswordFlag), "{err}");
    assert!(
        err.to_string()
            .contains("Password must be at least 8 characters long."),
        "{err}"
    );
}

#[test]
fn short_file_password_prompts_again() {
    let (_dir, path) = setup(Some(&FULL.replace("alicepassword", "short")));
    let prompter = FakePrompter {
        password: Some("longenough".into()),
        ..Default::default()
    };
    let config = resolve_with(&prompter, overrides(&path)).unwrap();
    assert_eq!(config.credentials.password, "longenough");
    assert!(config.save_if_changed().unwrap());
    assert!(fs::read_to_string(&path).unwrap().contains("longenough"));
}

#[test]
fn short_file_password_non_interactive_errors() {
    let (_dir, path) = setup(Some(&FULL.replace("alicepassword", "short")));
    let err = resolve_with(&non_interactive(), overrides(&path)).unwrap_err();
    assert!(matches!(err, Error::ShortPasswordFile { .. }), "{err}");
    assert!(
        err.to_string().contains(&path.display().to_string()),
        "{err}"
    );
}

#[test]
fn short_prompted_password_is_rejected() {
    let (_dir, path) = setup(Some("[credentials]\nusername = \"erin\"\n"));
    let prompter = FakePrompter {
        password: Some("short".into()),
        ..Default::default()
    };
    let err = resolve_with(&prompter, overrides(&path)).unwrap_err();
    assert!(matches!(err, Error::ShortPasswordPrompt), "{err}");
}

#[test]
fn non_interactive_missing_values_give_clear_errors() {
    let (_dir, path) = setup(None);
    let err = resolve_with(&non_interactive(), overrides(&path)).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("username is missing in"), "{msg}");
    assert!(msg.contains(&path.display().to_string()), "{msg}");
    assert!(msg.contains("-u"), "{msg}");

    let (_dir, path) = setup(Some("[credentials]\nusername = \"erin\"\n"));
    let msg = resolve_with(&non_interactive(), overrides(&path))
        .unwrap_err()
        .to_string();
    assert!(
        msg.contains(&format!(
            "password is missing in {}; add it there or pass -p",
            path.display()
        )),
        "{msg}"
    );

    let (_dir, path) = setup(Some(
        "[credentials]\nusername = \"erin\"\npassword = \"erinpassword\"\n",
    ));
    let msg = resolve_with(&non_interactive(), overrides(&path))
        .unwrap_err()
        .to_string();
    assert!(msg.contains("save path is missing in"), "{msg}");
    assert!(msg.contains("--path"), "{msg}");
}

#[test]
fn username_change_requires_new_password() {
    let (_dir, path) = setup(Some(FULL));
    let prompter = FakePrompter {
        password: Some("bobpassword".into()),
        ..Default::default()
    };
    let config = resolve_with(
        &prompter,
        CliOverrides {
            username: Some("bob".into()),
            ..overrides(&path)
        },
    )
    .unwrap();
    assert_eq!(config.credentials.username, "bob");
    assert_eq!(config.credentials.password, "bobpassword");

    let err = resolve_with(
        &non_interactive(),
        CliOverrides {
            username: Some("bob".into()),
            ..overrides(&path)
        },
    )
    .unwrap_err();
    assert!(matches!(err, Error::NewUserNeedsPassword { .. }), "{err}");
    assert!(err.to_string().contains("-p"), "{err}");
}

#[test]
fn empty_save_path_flag_is_rejected() {
    let (_dir, path) = setup(Some(FULL));
    for empty in ["", "   "] {
        let err = resolve_with(
            &FakePrompter::default(),
            CliOverrides {
                save_path: Some(empty.into()),
                ..overrides(&path)
            },
        )
        .unwrap_err();
        assert!(matches!(err, Error::EmptySavePath { .. }), "{err}");
    }
}

#[test]
fn empty_save_path_in_file_counts_as_missing() {
    let (_dir, path) = setup(Some(&FULL.replace("\"/old/path\"", "\"  \"")));
    let err = resolve_with(&non_interactive(), overrides(&path)).unwrap_err();
    assert!(err.to_string().contains("save path is missing"), "{err}");

    let prompter = FakePrompter {
        save_path: Some(" ".into()),
        ..Default::default()
    };
    let err = resolve_with(&prompter, overrides(&path)).unwrap_err();
    assert!(matches!(err, Error::EmptySavePath { .. }), "{err}");
}

#[test]
fn relative_save_path_in_file_is_relative_to_config_dir() {
    let (dir, path) = setup(Some(&FULL.replace("\"/old/path\"", "\"downloads\"")));
    let config = resolve_with(&FakePrompter::default(), overrides(&path)).unwrap();
    assert_eq!(
        config.download_options.save_path,
        dir.path().join("downloads")
    );
    // Resolving it is not a change to the file.
    assert!(!config.save_if_changed().unwrap());
}

#[test]
fn relative_save_path_flag_is_made_absolute() {
    let (_dir, path) = setup(Some(FULL));
    let config = resolve_with(
        &FakePrompter::default(),
        CliOverrides {
            save_path: Some("rel/dl".into()),
            ..overrides(&path)
        },
    )
    .unwrap();
    assert!(config.download_options.save_path.is_absolute());
    assert_eq!(config.download_options.save_path, abs("rel/dl"));
    config.save_if_changed().unwrap();
    let again = resolve_with(&non_interactive(), overrides(&path)).unwrap();
    assert_eq!(again.download_options.save_path, abs("rel/dl"));
}

#[test]
fn no_temp_file_left_behind() {
    let (dir, path) = setup(Some(FULL));
    let config = resolve_with(
        &FakePrompter::default(),
        CliOverrides {
            password: Some("changedpassword".into()),
            ..overrides(&path)
        },
    )
    .unwrap();
    config.save_if_changed().unwrap();
    let names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, [std::ffi::OsString::from(CONFIG_FILE)]);
}

#[cfg(unix)]
#[test]
fn saved_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, path) = setup(None);
    let prompter = FakePrompter {
        username: Some("u".into()),
        password: Some("upassword".into()),
        save_path: Some("/p".into()),
        ..Default::default()
    };
    resolve_with(&prompter, overrides(&path))
        .unwrap()
        .save_if_changed()
        .unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn parse_error_mentions_path_and_hint() {
    let (_dir, path) = setup(Some("this is = = not toml"));

    let err = resolve_with(&FakePrompter::default(), overrides(&path)).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains(&path.display().to_string()), "{msg}");
    assert!(msg.contains("delete it to set up again"), "{msg}");
}

#[test]
fn a_broken_password_line_is_reported_without_the_password() {
    for broken in [
        "[credentials]\nusername = \"alice\"\npassword = Secr3tPassw0rd\n",
        "[credentials]\nusername = \"alice\"\npassword = \"Secr3tPassw0rd\n",
        // Type errors quote the value itself.
        "[credentials]\nusername = \"alice\"\npassword = 20031205\n",
        "[credentials]\nusername = \"alice\"\npassword = 20031205.5\n",
    ] {
        let (_dir, path) = setup(Some(broken));
        let err = resolve_with(&non_interactive(), overrides(&path)).unwrap_err();
        let msg = err.to_string();
        assert!(!msg.contains("Secr3t"), "password leaked: {msg}");
        assert!(msg.contains("line 3"), "{msg}");
        assert!(matches!(err, Error::Parse { .. }));
    }
    // Written as an inline table on one line.
    let (_dir, path) = setup(Some(
        "credentials = { username = \"alice\", password = 20031205 }\n",
    ));
    let msg = resolve_with(&non_interactive(), overrides(&path))
        .unwrap_err()
        .to_string();
    assert!(!msg.contains("20031205"), "password leaked: {msg}");
    // A password given twice isn't told to use quotes it already has.
    let (_dir, path) = setup(Some(
        "[credentials]\nusername = \"alice\"\npassword = \"abcdefgh1\"\npassword = \"abcdefgh2\"\n",
    ));
    let msg = resolve_with(&non_interactive(), overrides(&path))
        .unwrap_err()
        .to_string();
    assert!(
        msg.contains("only once") && !msg.contains("abcdefgh"),
        "{msg}"
    );
    // Other mistakes still say where they are.
    let (_dir, path) = setup(Some("[download_options]\nmax_concurrency = \"three\"\n"));
    let msg = resolve_with(&non_interactive(), overrides(&path))
        .unwrap_err()
        .to_string();
    assert!(msg.contains("line 2"), "{msg}");
}

#[test]
fn credentials_debug_output_hides_the_password() {
    let c = Credentials {
        username: "alice".into(),
        password: "alicepassword".into(),
    };
    let shown = format!("{c:?}");
    assert!(
        shown.contains("alice") && !shown.contains("alicepassword"),
        "{shown}"
    );
}

#[test]
fn byte_order_mark_and_windows_line_endings_are_kept() {
    let original = FULL.replace('\n', "\r\n");
    let (_dir, path) = setup(Some(&format!("\u{feff}{original}")));
    let mut o = overrides(&path);
    o.password = Some("newpassword1".into());
    let config = resolve_with(&non_interactive(), o).unwrap();
    assert!(config.save_if_changed().unwrap());
    let written = fs::read_to_string(&path).unwrap();
    assert!(written.starts_with('\u{feff}'));
    assert!(
        !written.replace("\r\n", "").contains('\n'),
        "all line endings stay CRLF"
    );
    assert!(written.contains("password = \"newpassword1\""));
    assert!(written.contains("# My CMS settings"));
}

#[test]
fn a_file_with_mixed_line_endings_keeps_newlines_inside_values() {
    let original = format!("{FULL}note = \"\"\"a\nb\"\"\"\r\n");
    let (_dir, path) = setup(Some(&original));
    let mut o = overrides(&path);
    o.password = Some("newpassword1".into());
    let config = resolve_with(&non_interactive(), o).unwrap();
    assert!(config.save_if_changed().unwrap());
    let written = fs::read_to_string(&path).unwrap();
    assert!(written.contains("\"\"\"a\nb\"\"\""), "{written:?}");
}

#[test]
fn pasted_paths_lose_their_quotes() {
    assert_eq!(
        clean_prompted_path(r#"  "D:\CMS files"  "#),
        r"D:\CMS files"
    );
    assert_eq!(clean_prompted_path("'Downloads'"), "Downloads");
    assert_eq!(clean_prompted_path(" plain "), "plain");
}
