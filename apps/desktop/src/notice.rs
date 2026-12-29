//! What the window shows while the page of Langrad is not there, and the
//! notifications of the system.

/// Addresses of the notice. A link to `do/NAME` in it starts an action.
pub const SCHEME: &str = "langrad";

/// Windows shows the pages of an app under a name of its own.
pub fn address() -> &'static str {
    if cfg!(windows) {
        "http://langrad.localhost/"
    } else {
        "langrad://localhost/"
    }
}

#[derive(Clone, Default)]
pub struct Notice {
    pub title: String,
    pub text: String,
    /// Name of an action and the words on its button
    pub actions: Vec<(&'static str, String)>,
}

fn plain(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Notice {
    pub fn starting() -> Self {
        Self {
            title: "Langrad is starting".into(),
            ..Self::default()
        }
    }

    pub fn stopped() -> Self {
        Self {
            title: "Everything is stopped".into(),
            text: "Nothing new will start, also not in a terminal or at night. Training \
                   continues from its last saved point when you allow work again."
                .into(),
            actions: vec![("resume", "Allow work again".into())],
        }
    }

    pub fn html(&self) -> String {
        let actions: String = self
            .actions
            .iter()
            .map(|(name, words)| {
                format!("<a href=\"{}do/{name}\">{}</a> ", address(), plain(words))
            })
            .collect();
        format!(
            "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>Langrad</title><style>\
             :root{{color-scheme:light dark}}\
             body{{font:16px/1.5 system-ui,sans-serif;margin:20vh auto;max-width:34rem;padding:0 1.5rem}}\
             h1{{font-size:1.4rem}}p{{white-space:pre-wrap;overflow-wrap:anywhere}}\
             a{{display:inline-block;margin:.5rem .5rem 0 0;padding:.5rem 1rem;border:1px solid;\
             border-radius:.5rem;color:inherit;text-decoration:none}}\
             a:focus-visible{{outline:3px solid Highlight}}</style>\
             <main role=\"status\"><h1>{}</h1><p>{}</p>{actions}</main></html>",
            plain(&self.title),
            plain(&self.text)
        )
    }
}

/// The name of the action if this address is one.
pub fn action(url: &str) -> Option<&str> {
    url.strip_prefix(address())?.strip_prefix("do/")
}

/// The text goes in through a pipe, because every user of this computer can
/// see the arguments of programs. Quotes in it must not end the text.
#[cfg(any(target_os = "macos", test))]
fn script(text: &str) -> String {
    let mut safe = String::new();
    for c in text.chars().filter(|c| !c.is_control()).take(300) {
        if matches!(c, '"' | '\\') {
            safe.push('\\');
        }
        safe.push(c);
    }
    format!("display notification \"{safe}\" with title \"Langrad\"\n")
}

#[cfg(target_os = "macos")]
pub fn notify(text: &str) -> anyhow::Result<()> {
    use anyhow::Context;
    use std::{io::Write, process::Stdio};
    let mut child = std::process::Command::new("/usr/bin/osascript")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut to = child.stdin.take().context("no input")?;
    to.write_all(script(text).as_bytes())?;
    drop(to);
    child.wait()?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn notify(text: &str) -> anyhow::Result<()> {
    let text: String = text.chars().take(300).collect();
    notify_rust::Notification::new()
        .appname("Langrad")
        .summary("Langrad")
        .body(&text)
        .show()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_errors_cannot_become_a_page() {
        let n = Notice {
            title: "<b>".into(),
            text: "\"><script>x</script>".into(),
            actions: vec![("again", "Start again".into())],
        };
        let html = n.html();
        assert!(!html.contains("<script>") && !html.contains("<b>"));
        assert!(html.contains("do/again\">Start again</a>"));
    }

    #[test]
    fn actions_come_only_from_the_notice() {
        assert_eq!(action(&format!("{}do/resume", address())), Some("resume"));
        assert_eq!(action(address()), None);
        assert_eq!(action("http://127.0.0.1:5000/do/resume"), None);
    }

    #[test]
    fn a_name_cannot_become_a_command() {
        assert_eq!(
            script("a\" \n& (do shell script \"x\") \\"),
            "display notification \"a\\\" & (do shell script \\\"x\\\") \\\\\" with title \"Langrad\"\n"
        );
    }
}
