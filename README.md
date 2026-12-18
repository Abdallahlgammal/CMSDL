# CMSDL - CMS Downloader

A CLI application to download and sync content from GIU CMS (Course Management System).

## Features

- Download course materials from GIU CMS
- Support for batch downloads across multiple courses
- Interactive course selection
- Configurable download options
- Sorts files into sensible folders, even when professors mislabel them
- Keeps your folder in sync: new versions, moved files and duplicates are handled

## Installation

### Option 1: Download Precompiled Binary (Recommended)

Download the latest precompiled binary for your platform from the [GitHub Releases](https://github.com/Xart3mis/CMSDL/releases) page.

1. Go to the [Releases page](https://github.com/Xart3mis/CMSDL/releases)
2. Download the binary for your operating system
3. Extract the archive (if applicable)
4. Make the binary executable (Linux/macOS): `chmod +x cms_dl`
5. Optionally, move it to a directory in your PATH for easy access

### Option 2: Build from Source

**Prerequisites:** Rust and Cargo (install from [rustup.rs](https://rustup.rs/))

```bash
git clone https://github.com/Xart3mis/CMSDL.git
cd CMSDL
cargo build --release
```

The compiled binary will be available at `target/release/cms_dl`.

## Usage

### First Run

On the first run, if no configuration file exists, the application asks for what it needs:

```bash
cargo run
# or if installed:
./cms_dl
```

You'll be asked to provide:
- Username
- Password (minimum 8 characters)
- Download path

### Command Line Arguments

```bash
cms_dl [OPTIONS]
```

- `-u, --username <USERNAME>` - Your GIU account username
- `-p, --password <PASSWORD>` - Your GIU account password (one starting with `-` works too)
- `--path <PATH>` - Where all downloaded content is saved
- `--config <PATH>` - Use this config file instead of `./config.toml`
- `--courses <IDS>` - Course IDs to download (downloads all if not specified), e.g. `--courses=34,2488`
- `--pick` - Choose the courses from a list for this run
- `-h, --help` - Print help information
- `-V, --version` - Print version

`-u`, `-p` and `--path` are applied **on top of** your existing settings, and each can be
given on its own (e.g. `cms_dl --path D:\CMS` only changes the save folder). Anything still
missing is asked for. New or changed settings are written to the config file only after
the login works, so a mistyped password is never saved. Changing the username needs the
password too (`-u` with `-p`, or answer the prompt). A relative `--path` is resolved
against the current folder before it is saved.

When the tool isn't running in a terminal (a scheduled task, a script, or with its output
redirected), it can't ask, so a missing username, password or save folder stops the run
with an error that names the value and the full path of the config file.

**Scheduled tasks** start in `C:\Windows\System32` unless told otherwise, so `./config.toml`
is looked for there. Set the task's "Start in" folder to where your `config.toml` is, or
pass `--config C:\path\to\config.toml`.

### Examples

```bash
# Run with the existing config.toml
cms_dl

# First run without prompts
cms_dl -u your_username -p your_password --path ./Downloads

# Download specific courses only
cms_dl --courses=34,2488,156
```

If an ID passed to `--courses` doesn't match one of your courses, the tool stops and lists
your courses with their IDs instead of downloading everything.

#### Choosing courses
With `--pick`, or `interactive_filtering = true` in the config (and no `--courses`), a list
of your courses is shown:
- Arrow keys move, Space selects/deselects, `a` selects or clears all, Enter confirms
- Esc or `q` cancels without downloading (exit code 0)
- Enter with nothing selected also stops without downloading (exit code 0)

Each entry shows the course code, title and semester.

When the tool isn't running in a terminal (e.g. a scheduled task), the list is skipped and
all courses are downloaded; with `--pick` the run stops at once with an error instead.

### Exit codes

| Code | Meaning |
|------|---------|
| 0 | Everything was downloaded or already up to date (files no longer on the CMS don't count as failures), or there was nothing to download |
| 1 | The run could not start or was stopped by an error (unknown option, bad config, login failed, another run using the same folder, ...) |
| 2 | The run finished but some files failed; run again to retry them |

`--help` and `--version` exit with 0. A run stopped with Ctrl+C ends with Windows' own
code for that (not 0, 1 or 2); nothing is lost, the next run carries on.

## Configuration File

Settings are stored in `config.toml` in the current working directory (or the file given
with `--config`). It is created after the first successful login and updated when you
pass `-u`, `-p` or `--path`. Updates change only those values: your comments, formatting,
line endings and any other entries are kept (unknown entries are reported as a warning,
in case of a typo). The optional entries fall back to their defaults; username, password
and save folder are asked for (or, without a terminal, reported as missing). If the file
can't be read, the error names the file, the line and the problem, without ever quoting
the password line; fix it or delete it to set up again. The 8-character password rule
applies to the password in the file and to `-p` as well. A relative `save_path` in the
file is relative to the config file's folder.

### Configuration Entries

```toml
[credentials]
username = "your_username"
password = "your_password"

[general_options]
# Show the course list to choose from. Default: false
interactive_filtering = false

[download_options]
# Files downloaded at the same time. Default: 3, at most 8
max_concurrency = 3

# Largest file to download, in bytes. Default: 2 GB; 0 means no limit.
# Larger files are listed as "not available" in the summary.
max_file_size = 104857600  # 100 MB

# Where downloaded content is saved
save_path = "/path/to/downloads"
```

| Entry | Required | Default | Description |
|-------|----------|---------|-------------|
| `credentials.username` | Yes | | Your GIU CMS account username |
| `credentials.password` | Yes | | Your GIU CMS account password (minimum 8 characters) |
| `general_options.interactive_filtering` | No | false | Show the course list before downloading |
| `download_options.save_path` | Yes | | Folder where all content is saved |
| `download_options.max_concurrency` | No | 3 | Number of files downloaded at the same time (at most 8) |
| `download_options.max_file_size` | No | 2 GB | Files larger than this many bytes are not downloaded (0 = no limit) |

On Windows, write paths with doubled backslashes or forward slashes:
`save_path = "C:\\Users\\JohnDoe\\Downloads\\GIU"` or `save_path = "C:/Users/JohnDoe/Downloads/GIU"`.

## How It Works

1. **Login**: signs in to GIU CMS with your credentials (the login is confirmed once the course list loads)
2. **Courses**: reads your course list, then lets you pick courses or takes all of them
3. **Content**: reads the list of files on each course page
4. **Sync**: works out what is new, updated, moved or already there, then downloads only what is needed

### Download layout
Files are saved as `<save_path>/<Semester>/<CODE - Course Title>/<Category>/<Title>.<ext>`,
e.g. `Winter 2026/CSEN303 - Software Engineering/Lectures/Lecture 5 - Database.pdf`.
A course without a semester name goes under `Season <id>`.

Professors often label CMS material inconsistently, so the category comes from the
file's **title** whenever it is clear ("Sheet 3 Solution", "Lecture 5", "Syllabus",
"Midterm", "Homework 2", ...) and from the CMS label otherwise. A title that starts with
"Lecture 7", "Sheet 4", "Lab 3" etc. goes by that first word. Categories: Course Info,
Lectures, Tutorials, Tutorial Solutions, Extra Problems, Assignments,
Assignment Solutions, Labs, Lab Solutions, Projects, Exams, Exam Solutions, Solutions,
Books, Examples, Forms, Guidelines, Supplementary Notes, Other. Titles in German and
Arabic (Folien, Klausur, Kapitel, محاضرة, واجب, الشيت, ...) are recognised too. Formula
sheets go to Supplementary Notes. "Solution" counts as an answer key only next to a
document word or number ("Sheet 3 Solution", "Solution 2"), so "Pharmaceutical Solutions"
or "Lab 1 - Preparation of Solutions" stay with lectures and labs. When the CMS label is
specific (lecture slides, lab manual...), weak title words like "instructions", "sample",
"examples" or "forms" don't override it, and "Tutorial on …" or "Exercises for …" in a file
labelled as a lecture stays a lecture. A title ending in "Grades", "Marks", "Results" or
"Groups" goes to Course Info ("Assignment 4 Grades"). A CMS label the tool doesn't know
becomes a folder of that name. Rules live in `src/downloader/sorting.rs`.

Other folders and files in a course folder:
- `Descriptions/` - the text of CMS items (announcements, and notes attached to files),
  rewritten when the text on the CMS changes. Each week's description and announcement
  are collected in `Weekly notes.txt`. A file there that the tool didn't write (your own
  notes) is never overwritten; the CMS text gets a ` (2)` name instead. If you edit a
  note the tool wrote, your version is kept and newer CMS text goes to
  `<name> (CMS).txt`.
- `Videos.txt` - links to the course's videos (CMS videos and YouTube/Vimeo links),
  which are not downloaded. If you already have a `Videos.txt` of your own, the list goes
  to `Videos (CMS).txt`.

Names are made safe for Windows and kept short enough (paths stay under 240 characters,
counted the way Windows counts them) for Explorer and Office to open them. Long names
keep their start and end ("… Part 2"), so names that differ only at the end stay
different. Invisible characters (zero-width and text-direction marks) are removed. If
your save folder is so deep that some paths still go over Windows' 260-character limit,
the summary warns you. Items with the same name get ` (2)`, ` (3)`… suffixes. An item with
several files gets one entry per file (`Lab 2 (file 2).zip`). Source-code files
(`.py`, `.java`, `.c`, ...) keep their exact name, including underscores and case.

Downloads are written to a `<name>.cmsdl-part` file first (state files to `*.cmsdl-tmp`), so a failed download leaves
nothing half-written behind; such files left by a run that was killed are deleted at the
start of the next run. Other programs' `.part` files are never touched. A finished
download never replaces a file that appeared at its name during the run.

A download that turns out to be a web page (for example the CMS login page served in
place of a PDF) is rejected and reported as failed, not saved as a broken file. Files
from download scripts (`download.aspx?id=…`) are named after what the server sends
(`Week 3.pdf`, not `Week 3.aspx`); when the server gives no name or type, the file's
first bytes decide. An empty file is not saved; it is listed as not available and tried
again next run. A download whose size wasn't announced and that ends cut off (a PDF or
Office file missing its end) is reported as failed. Each file may take up to 3 hours.

Links to other sites (Google Drive, OneDrive, ...) are fetched without your CMS login: your
username and password are only ever sent to the CMS itself. If such a link opens a web
page rather than a file, it is listed as not available with the link to open in a
browser. Files from other sites are marked as downloaded from the internet, so Windows
and Office open them with the usual protections.

### Keeping the folder in sync
The tool remembers which CMS upload each file came from, in `.cmsdl-links.tsv` in the
save folder, together with the course each file belongs to. The list is saved regularly
during a run; files saved by a run that was interrupted (closed window, power cut) are
recognised by name next time, so nothing is downloaded twice (`.cmsdl-running` marks a
run that didn't finish). Outside that case, a file of yours that happens to have the
name the CMS file would get is left alone and the CMS file is saved next to it. If the list exists but
can't be read, the run stops instead of starting over; damaged lines are skipped with a
warning and the original is kept as `.cmsdl-links.tsv.bak`. That lets it:
- **Save new versions**: when a professor replaces a file, the new version is saved
  next to the old one as `<Title> (updated <upload date>).<ext>`; the old file is kept.
- **Move instead of re-download**: when a file now belongs in another folder (the
  sorting rules improved, or the course was renamed on the CMS), the existing file is
  moved there and empty folders are removed. Upgrading from an older version of the
  tool therefore just reorganises your folder. Renaming a semester on the CMS is handled
  the same way. A move never overwrites a file that is already there, and files only
  move within their own course: a file two courses share is saved in each of them and
  never pulled from one into the other, and a course you retake is kept apart.
- **Skip duplicates**: professors sometimes upload the same file twice. Each new download
  is compared byte-for-byte with the other files of its course, including files you put
  there yourself; identical new copies are removed (the one that sorts first is kept, and
  a file that was already there always wins) and listed in `.cmsdl-duplicates.txt`. Your
  own files are never removed. If you delete or change the kept copy (annotate it, say),
  the other one is downloaded again.

If you delete a downloaded file, the next run downloads it again.

**A file landed in the wrong folder?** Moving it by hand doesn't stick: the next run
downloads it again into the folder the rules pick. Change the rules in `sorting.rs`
instead; the next run then moves the file for you.

**Starting over**: delete `.cmsdl-links.tsv` and `.cmsdl-duplicates.txt` from the save
folder. Existing files are then taken as current, matched by name.

Only one run can use a save folder at a time (`.cmsdl.lock` marks a folder in use; it is
released automatically when the run ends, even if it crashes).

### Retries and summary
Network hiccups (dropped connections, timeouts, HTTP 408/429/5xx) are retried, up to 3
attempts per file in total; a busy server's "retry after" hint is respected (up to a
minute). If the CMS itself refuses 3 files in a row with HTTP 401, the tool checks
whether your login still opens the CMS home page. If it does, those files are just
locked and the run goes on; if not, the login has stopped working (refusals from other
sites don't count) and the remaining files are not tried; they are all listed as
failed, nothing is dropped silently. At the end a summary shows what was
downloaded, updated, moved, already up to date, skipped as duplicates and failed, plus
any warnings.

Files the professor removed from the CMS (HTTP 404/410), empty files, links that open a
web page and files over `max_file_size` are listed separately as **not available**. They are not retried and don't make the run
count as failed. Re-running only fetches what's missing. If the layout of a course page
changes so that some items can't be read, the summary warns about it.

## Security Notes

- The `config.toml` file contains your credentials in plain text
- Ensure the configuration file has appropriate permissions
- The file is included in `.gitignore` to prevent accidental commits
- `-p` on the command line stays in your shell history and is visible in the process
  list (and in a scheduled task's settings); prefer the prompt or the config file
- On Windows the file gets your user folder's normal permissions; on macOS/Linux it is
  made readable only by you

## Troubleshooting

### "No config file at ..."
This is normal on first run. The application asks for your settings and saves them once
the login works.

### "... is missing in C:\Windows\System32\config.toml"
The tool ran in a different folder than you expected (typical for scheduled tasks). See
"Scheduled tasks" above.

### "... is a file, not a folder"
`save_path` (or `--path`) names an existing file. Choose a folder.

### "Password must be at least 8 characters long"
Passwords must be at least 8 characters, whether typed at the prompt, passed with `-p` or
written in `config.toml`.

### "another cms_dl run is already downloading into ..."
Only one run can use a save folder at a time. Wait for the other run to finish (check
for another open terminal or a scheduled task).

### Login fails
- Verify your username and password (the CMS answers HTTP 401 when they are wrong)
- Check your internet connection
- Ensure you can log in to GIU CMS through a web browser

### "Could not find the course list", "could not read any of its rows" / files missing
GIU may have changed the CMS page layout. Save the pages the tool fetches and inspect them:
```powershell
$env:CMSDL_DUMP_DIR = "cms_dump"; cms_dl; Remove-Item Env:CMSDL_DUMP_DIR
```
(The last part switches saving off again, so later runs in that window don't keep
saving pages.)
The saved pages contain your name and course data; don't share them publicly.

### Testing against another server
`CMSDL_BASE_URL` points the tool at another address (used for testing with a local mock
server). Your password is sent to that address, so only `http://` or `https://` on this
computer (`localhost`, `127.0.0.1`, `[::1]`) is accepted, without a user name, password,
query or `#` part. Any other value stops the run with an error; the real CMS is never
used in its place.

## Development

```bash
cargo test                       # unit tests, parser fixtures and a local mock-server download test
cargo clippy --all-targets
cargo build --release
```

## Contributing

Contributions are welcome! Please feel free to submit issues or pull requests.
