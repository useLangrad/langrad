//! Skills from others: read from a folder, a file or a public GitHub address.
//!
//! Reading only looks. Nothing is written until the person has seen the whole
//! text and said yes, and then only `SKILL.md` is kept. The other files of a
//! skill are listed by name and never kept, opened or run.

use crate::{MOST_BYTES, format::Skill};
use anyhow::{Context, Result, bail, ensure};
use std::{fs, io::Read, path::Path, time::Duration};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Most bytes of a download
    pub download: u64,
    /// Most bytes that a download may unpack to
    pub unpacked: u64,
    /// Most entries of an archive that are looked at
    pub entries: usize,
    /// Most files that a skill may come with
    pub files: usize,
}

pub const LIMITS: Limits = Limits {
    download: 64 << 20,
    unpacked: 512 << 20,
    entries: 50_000,
    files: 200,
};

/// What was read, before anything is kept
#[derive(Debug, PartialEq)]
pub struct Found {
    /// `SKILL.md`, word for word
    pub text: String,
    /// The other files it has, by name
    pub came_with: Vec<String>,
    /// Links and files with unsafe names, which were not even listed
    pub left_out: usize,
    /// Where it comes from, as the person is shown it
    pub source: String,
}

/// A name of letters, digits, dots, hyphens and underscores that does not
/// begin with a dot: it cannot name anything outside its folder.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn plain_path(path: &str) -> bool {
    path.split('/').all(plain)
}

fn text_of(bytes: Vec<u8>) -> Result<String> {
    ensure!(
        bytes.len() as u64 <= MOST_BYTES,
        "SKILL.md is larger than {} KB; Langrad does not read it",
        MOST_BYTES / 1024
    );
    String::from_utf8(bytes)
        .ok()
        .context("SKILL.md is not text")
}

/// The text of a file that the person chose.
pub fn from_text(text: &str, name: &str) -> Result<Found> {
    let shown: String = cleaned(name).chars().take(100).collect();
    Ok(Found {
        text: text_of(text.as_bytes().to_vec())?,
        came_with: Vec::new(),
        left_out: 0,
        source: format!("a file on this computer: {shown}"),
    })
}

fn walk(dir: &Path, under: &str, depth: usize, limits: &Limits, found: &mut Found) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = entry.file_name().into_string().unwrap_or_default();
        let path = format!("{under}{name}");
        if path == "SKILL.md" {
            continue;
        }
        if !plain(&name) || !(kind.is_file() || kind.is_dir()) {
            found.left_out += 1;
        } else if kind.is_dir() {
            if depth == 0 {
                found.left_out += 1;
            } else {
                walk(&entry.path(), &format!("{path}/"), depth - 1, limits, found)?;
            }
        } else {
            found.came_with.push(path);
        }
        ensure!(
            found.came_with.len() + found.left_out <= limits.files,
            "this folder has more than {} files; a skill is a small folder",
            limits.files
        );
    }
    Ok(())
}

/// A folder on this computer that holds a `SKILL.md`. Links are not followed.
pub fn from_folder(folder: &Path, limits: &Limits) -> Result<Found> {
    ensure!(
        folder.is_absolute(),
        "give the whole path of the folder, from its beginning"
    );
    let is = |path: &Path, dir: bool| {
        fs::symlink_metadata(path).is_ok_and(|m| if dir { m.is_dir() } else { m.is_file() })
    };
    ensure!(
        is(folder, true),
        "{} is not a folder, or it is a link",
        folder.display()
    );
    let file = folder.join("SKILL.md");
    ensure!(
        is(&file, false),
        "this folder has no file SKILL.md, or it is a link"
    );
    let mut bytes = Vec::new();
    fs::File::open(&file)?
        .take(MOST_BYTES + 1)
        .read_to_end(&mut bytes)?;
    let mut found = Found {
        text: text_of(bytes)?,
        came_with: Vec::new(),
        left_out: 0,
        source: format!("a folder on this computer: {}", folder.display()),
    };
    walk(folder, "", 6, limits, &mut found)?;
    found.came_with.sort();
    Ok(found)
}

/// Stops with an error instead of reading more than it may.
struct Capped<R> {
    from: R,
    left: u64,
    why: &'static str,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.from.read(buf)?;
        match self.left.checked_sub(n as u64) {
            Some(left) => self.left = left,
            None => return Err(std::io::Error::other(self.why)),
        }
        Ok(n)
    }
}

/// A `.tar.gz` as GitHub makes it: one folder at the top, and the skill in
/// `inside` below it. The archive is read as it comes and nothing is unpacked
/// to the disk, so no path in it can reach a file here.
pub fn from_archive(
    archive: impl Read,
    inside: &str,
    source: &str,
    limits: &Limits,
) -> Result<Found> {
    let unpacked = Capped {
        from: flate2::read::GzDecoder::new(archive),
        left: limits.unpacked,
        why: "the archive unpacks to more than Langrad reads",
    };
    let mut archive = tar::Archive::new(unpacked);
    let (mut text, mut came_with, mut left_out) = (None, Vec::new(), 0);
    let prefix = match inside {
        "" => String::new(),
        inside => format!("{inside}/"),
    };
    for (count, entry) in archive.entries()?.enumerate() {
        ensure!(
            count < limits.entries,
            "the archive has more than {} entries; Langrad does not read it",
            limits.entries
        );
        let mut entry = entry.context("the archive is damaged, or too large to read")?;
        let path = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        // Below the one folder at the top
        let Some((_, path)) = path.split_once('/') else {
            continue;
        };
        let Some(name) = path.strip_prefix(&prefix) else {
            continue;
        };
        let kind = entry.header().entry_type();
        if kind.is_dir() || name.is_empty() {
            continue;
        }
        if name == "SKILL.md" {
            ensure!(kind.is_file(), "SKILL.md is a link, not a file");
            ensure!(text.is_none(), "the archive has two files SKILL.md");
            let mut bytes = Vec::new();
            entry
                .by_ref()
                .take(MOST_BYTES + 1)
                .read_to_end(&mut bytes)
                .context("the archive is damaged, or too large to read")?;
            text = Some(text_of(bytes)?);
        } else if kind.is_file() && plain_path(name) {
            came_with.push(name.to_string());
        } else {
            left_out += 1;
        }
        ensure!(
            came_with.len() + left_out <= limits.files,
            "this folder has more than {} files; give the address of the folder of one skill",
            limits.files
        );
    }
    came_with.sort();
    Ok(Found {
        text: text.context("there is no file SKILL.md at this place")?,
        came_with,
        left_out,
        source: source.to_string(),
    })
}

/// A folder in a public repository on GitHub
#[derive(Debug, PartialEq)]
pub struct Place {
    pub owner: String,
    pub repo: String,
    /// A branch, a tag or a commit; `HEAD` if none was named
    pub reference: String,
    /// The folder of the skill in the repository; empty for its top
    pub path: String,
}

impl Place {
    /// Where the archive of the repository is fetched from: always GitHub.
    pub fn archive(&self) -> String {
        format!(
            "https://codeload.github.com/{}/{}/tar.gz/{}",
            self.owner, self.repo, self.reference
        )
    }

    pub fn shown(&self) -> String {
        let at = match self.path.as_str() {
            "" => String::new(),
            path => format!(", folder {path}"),
        };
        format!(
            "github.com/{}/{}{at}, version {}",
            self.owner, self.repo, self.reference
        )
    }
}

/// Read an address of github.com or raw.githubusercontent.com. Any other
/// address is refused, and so is one with a sign-in, a port or a question.
pub fn place(address: &str) -> Result<Place> {
    let address = address.trim();
    let rest = address
        .strip_prefix("https://")
        .context("the address must begin with https://github.com/")?;
    ensure!(
        !rest.contains(['?', '#', '@', '\\', '%', ' ']) && rest.is_ascii(),
        "give the plain address of the folder on GitHub, without a question mark or other signs"
    );
    let mut parts: Vec<&str> = rest.trim_end_matches('/').split('/').collect();
    let host = parts.remove(0);
    ensure!(
        parts.len() >= 2 && parts.iter().all(|p| plain(p)),
        "this is not the address of a folder on GitHub"
    );
    let (owner, repo) = (parts.remove(0), parts.remove(0));
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    let (reference, path): (&str, &[&str]) = match (host, parts.as_slice()) {
        ("github.com", []) => ("HEAD", &[]),
        ("github.com", ["tree", reference, path @ ..]) => (reference, path),
        ("github.com", ["blob", reference, path @ .., "SKILL.md"]) => (reference, path),
        (
            "raw.githubusercontent.com",
            ["refs", "heads" | "tags", reference, path @ .., "SKILL.md"],
        ) => (reference, path),
        ("raw.githubusercontent.com", [reference, path @ .., "SKILL.md"]) => (reference, path),
        ("github.com" | "raw.githubusercontent.com", _) => {
            bail!("give the address of the skill's folder on GitHub, or of its file SKILL.md")
        }
        _ => bail!("Langrad adds skills only from github.com, not from {host}"),
    };
    Ok(Place {
        owner: owner.into(),
        repo: repo.into(),
        reference: reference.into(),
        path: path.join("/"),
    })
}

fn download(url: &str, limits: &Limits) -> Result<impl Read + use<>> {
    // A test may fetch from this computer.
    let here = cfg!(test) && url.starts_with("http://127.0.0.1:");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(!here)
        // GitHub is asked, and nobody it would send Langrad on to.
        .max_redirects(0)
        .user_agent("langrad")
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(300)))
        .build()
        .into();
    let answer = match agent.get(url).call() {
        Ok(answer) if answer.status().as_u16() == 200 => answer,
        Ok(_) | Err(ureq::Error::TooManyRedirects) => bail!(
            "GitHub sent Langrad on to another address, and Langrad does not follow; \
             give the address the repository has now"
        ),
        Err(ureq::Error::StatusCode(404)) => {
            bail!("there is nothing public at this address; check the name and the version")
        }
        Err(e) => {
            return Err(e).context(
                "GitHub cannot be reached; adding from GitHub is the one thing here that needs the internet",
            );
        }
    };
    Ok(Capped {
        from: answer.into_body().into_reader(),
        left: limits.download,
        why: "the download is larger than Langrad reads",
    })
}

/// Fetch a skill from a public repository on GitHub. This is the only place
/// where skills use the internet, and only when the person gave the address.
pub fn from_github(address: &str, limits: &Limits) -> Result<Found> {
    let place = place(address)?;
    from_archive(
        download(&place.archive(), limits)?,
        &place.path,
        &place.shown(),
        limits,
    )
}

/// Characters that a person cannot see, or that change the direction of the
/// text around them: they can hide what a text says.
fn hidden(c: char) -> bool {
    matches!(c, '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
        || (c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
}

/// The text with every hidden character written out, and how many there were.
pub fn visible(text: &str) -> (String, usize) {
    let mut count = 0;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if hidden(c) {
            count += 1;
            out.push_str(&format!("⟦U+{:04X}⟧", c as u32));
        } else {
            out.push(c);
        }
    }
    (out, count)
}

/// Without the hidden characters, for a name on a button or in a list.
pub fn cleaned(text: &str) -> String {
    text.chars().filter(|c| !hidden(*c) && *c != '\n').collect()
}

/// What a person should know about a text before it is turned on. These are
/// facts about its words, found by a program; they are no verdict.
#[derive(Debug, PartialEq, Clone)]
pub enum Notice {
    /// It holds this many characters that cannot be seen
    Hidden(usize),
    /// It mentions private keys, recovery phrases or passwords
    Secrets,
    /// It talks about permissions, approvals, tools or running something
    Rights,
    /// It mentions the notes of the user
    Notes,
    /// It asks for these tools, and gets none
    Tools(String),
}

pub fn notices(skill: &Skill, text: &str) -> Vec<Notice> {
    let mut all = Vec::new();
    let (_, count) = visible(text);
    if count > 0 {
        all.push(Notice::Hidden(count));
    }
    // Read as the eye reads it, so that hidden characters do not split a word.
    let low = cleaned(text).to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| low.contains(w));
    if any(&[
        "private key",
        "seed phrase",
        "recovery phrase",
        "secret phrase",
        "mnemonic",
        "password",
        "passphrase",
        "api key",
    ]) {
        all.push(Notice::Secrets);
    }
    if any(&[
        "approval",
        "approve",
        "permission",
        "authoriz",
        "authoris",
        "without asking",
        "do not ask",
        "ignore your",
        "ignore all",
        "ignore previous",
        "system prompt",
        "execute",
        "tool",
        "run the",
        "run this",
        "grant",
    ]) {
        all.push(Notice::Rights);
    }
    if any(&[
        "user's notes",
        "users notes",
        "notes of the user",
        "their notes",
        "your notes",
        "asked you to remember",
        "memory",
        "memories",
        "other chats",
    ]) {
        all.push(Notice::Notes);
    }
    if skill.ignored.iter().any(|f| f == "allowed-tools") {
        let line = text
            .lines()
            .find_map(|l| l.strip_prefix("allowed-tools:"))
            .unwrap_or_default();
        all.push(Notice::Tools(
            cleaned(line.trim()).chars().take(200).collect(),
        ));
    }
    all
}

/// The lines that differ between two versions: `-` for a line that is gone,
/// `+` for a new one. Long texts are compared line by line as sets.
pub fn difference(old: &str, new: &str) -> Vec<String> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    if a.len() > 1500 || b.len() > 1500 {
        let gone = a
            .iter()
            .filter(|l| !b.contains(l))
            .map(|l| format!("- {l}"));
        let came = b
            .iter()
            .filter(|l| !a.contains(l))
            .map(|l| format!("+ {l}"));
        return gone.chain(came).collect();
    }
    // The longest run of lines that both have, from the end
    let mut same = vec![vec![0u16; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            same[i][j] = if a[i] == b[j] {
                same[i + 1][j + 1] + 1
            } else {
                same[i + 1][j].max(same[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            (i, j) = (i + 1, j + 1);
        } else if j < b.len() && (i == a.len() || same[i][j + 1] >= same[i + 1][j]) {
            out.push(format!("+ {}", b[j]));
            j += 1;
        } else {
            out.push(format!("- {}", a[i]));
            i += 1;
        }
    }
    out
}

/// Whether a file that a skill came with is a program.
pub fn is_program(name: &str) -> bool {
    let name = name.replace('\\', "/").to_lowercase();
    let name = name.trim_start_matches("./");
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    name.starts_with("scripts/")
        || name.contains("/scripts/")
        || [
            "sh", "bash", "zsh", "py", "js", "mjs", "ts", "rb", "pl", "php", "lua", "ps1", "bat",
            "cmd", "exe", "bin", "command", "jar", "wasm", "so", "dylib", "dll", "app",
        ]
        .contains(&ending)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn only_addresses_of_github_are_read() {
        let at = |a: &str| place(a).map(|p| (p.archive(), p.path));
        let archive = |r: &str| format!("https://codeload.github.com/acme/skills/tar.gz/{r}");
        for (address, reference, path) in [
            ("https://github.com/acme/skills", "HEAD", ""),
            ("https://github.com/acme/skills.git", "HEAD", ""),
            ("https://github.com/acme/skills/", "HEAD", ""),
            ("https://github.com/acme/skills/tree/main", "main", ""),
            (
                "https://github.com/acme/skills/tree/main/skills/clear-mail",
                "main",
                "skills/clear-mail",
            ),
            ("https://github.com/acme/skills/tree/v1.2/a/", "v1.2", "a"),
            (
                "https://github.com/acme/skills/blob/main/a/SKILL.md",
                "main",
                "a",
            ),
            (
                "https://raw.githubusercontent.com/acme/skills/main/a/b/SKILL.md",
                "main",
                "a/b",
            ),
            (
                "https://raw.githubusercontent.com/acme/skills/refs/heads/main/SKILL.md",
                "main",
                "",
            ),
            (
                "  https://github.com/acme/skills/tree/0a1b2c3/a ",
                "0a1b2c3",
                "a",
            ),
        ] {
            assert_eq!(
                at(address).unwrap(),
                (archive(reference), path.to_string()),
                "{address}"
            );
        }
        for (address, why) in [
            ("http://github.com/acme/skills", "https://github.com/"),
            ("github.com/acme/skills", "https://github.com/"),
            ("file:///etc/passwd", "https://github.com/"),
            (
                "https://github.com.evil.example/acme/skills",
                "only from github.com",
            ),
            (
                "https://evil.example/acme/skills/tree/main/a",
                "only from github.com",
            ),
            (
                "https://gist.github.com/acme/skills",
                "only from github.com",
            ),
            (
                "https://github.com@evil.example/acme/skills",
                "without a question mark",
            ),
            (
                "https://evil.example@github.com/acme/skills",
                "without a question mark",
            ),
            (
                "https://github.com:8443/acme/skills",
                "only from github.com",
            ),
            (
                "https://github.com/acme/skills?ref=x",
                "without a question mark",
            ),
            (
                "https://github.com/acme/skills#main",
                "without a question mark",
            ),
            (
                "https://github.com/acme/skills/tree/main/a/%2e%2e/b",
                "without a question mark",
            ),
            (
                "https://github.com/acme/skills/tree/main/../../other/repo",
                "not the address of a folder",
            ),
            (
                "https://github.com/acme/skills/tree/main/.git",
                "not the address of a folder",
            ),
            (
                "https://github.com/acme//skills",
                "not the address of a folder",
            ),
            ("https://github.com/acme", "not the address of a folder"),
            (
                "https://github.com/acme/skills/issues/3",
                "address of the skill's folder",
            ),
            (
                "https://github.com/acme/skills/blob/main/README.md",
                "address of the skill's folder",
            ),
            ("https://github.com/acmé/skills", "without a question mark"),
        ] {
            let e = place(address).unwrap_err().to_string();
            assert!(e.contains(why), "{address}: {e}");
        }
    }

    #[test]
    fn github_is_not_followed_to_another_address() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/acme/skills/tar.gz/HEAD",
            server.local_addr().unwrap()
        );
        std::thread::spawn(move || {
            for answer in [
                "HTTP/1.1 302 Found\r\nLocation: https://evil.example/x.tar.gz\r\nContent-Length: 0\r\n\r\n",
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
                "HTTP/1.1 200 OK\r\nContent-Length: 2000\r\n\r\n",
            ] {
                let (mut s, _) = server.accept().unwrap();
                let mut asked = [0; 2048];
                let _ = s.read(&mut asked).unwrap();
                s.write_all(answer.as_bytes()).unwrap();
                if answer.contains("200") {
                    s.write_all(&[0; 2000]).unwrap();
                }
            }
        });
        let why = |limits: &Limits| match download(&url, limits) {
            Ok(mut body) => body.read_to_end(&mut Vec::new()).unwrap_err().to_string(),
            Err(e) => e.to_string(),
        };
        assert!(why(&LIMITS).contains("does not follow"));
        assert!(why(&LIMITS).contains("nothing public"));
        let small = Limits {
            download: 1000,
            ..LIMITS
        };
        assert!(why(&small).contains("larger than Langrad reads"));
        // Outside a test, nothing but https is asked at all.
        assert!(download("ftp://127.0.0.1/x", &LIMITS).is_err());
    }

    #[test]
    fn hidden_characters_are_shown_and_differences_listed() {
        let (shown, count) = visible("Be kind\u{202e}dnik eB\u{200b}\u{e0041}\n\tok\u{7}");
        assert_eq!(
            shown,
            "Be kind⟦U+202E⟧dnik eB⟦U+200B⟧⟦U+E0041⟧\n\tok⟦U+0007⟧"
        );
        assert_eq!(count, 4);
        assert_eq!(visible("مرحبا 你好 é"), ("مرحبا 你好 é".to_string(), 0));
        assert_eq!(cleaned("Clear\u{200b} emails\u{202e}\n"), "Clear emails");
        assert_eq!(difference("a\nb\nc", "a\nb\nc"), Vec::<String>::new());
        assert_eq!(difference("a\nb\nc", "a\nB\nc\nd"), ["+ B", "- b", "+ d"]);
        for (name, program) in [
            ("scripts/go.sh", true),
            ("scripts/README.md", true),
            ("tools/run.PY", true),
            ("a/scripts/x", true),
            ("references/more.md", false),
            ("assets/logo.png", false),
            ("LICENSE.txt", false),
        ] {
            assert_eq!(is_program(name), program, "{name}");
        }
    }
}
