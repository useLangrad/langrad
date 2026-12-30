//! Skills: instructions for one job, which the user turns on for a chat.
//!
//! A skill is a folder with a file `SKILL.md`, in the open Agent Skills format
//! (agentskills.io/specification), kept under `skills/` in Langrad's folder.
//! Langrad reads the text and nothing else: no program of a skill is ever
//! run, and the field `allowed-tools` grants nothing.

pub mod add;
mod format;
pub mod ours;
mod store;

pub use format::{Skill, fingerprint, name_from, parse, written};
pub use store::{Entry, Maker, Skills, Stored};

use anyhow::{Result, ensure};

/// Most skills that are on in one chat
pub const MOST_AT_ONCE: usize = 3;
/// From this many tokens a skill is called large
pub const LARGE_FROM: usize = 1000;
/// Most bytes of a `SKILL.md` that Langrad reads
pub const MOST_BYTES: u64 = 256 * 1024;

/// Most tokens that the skills of a chat take together: half of what the
/// model reads at once, so that the conversation keeps the other half.
pub fn most_tokens(context: usize) -> usize {
    context / 2
}

/// Whether these skills may be on together, before their size is known.
pub fn together(names: &[String]) -> Result<()> {
    ensure!(
        names.len() <= MOST_AT_ONCE,
        "at most {MOST_AT_ONCE} skills can be on at once; turn one off first"
    );
    for (at, name) in names.iter().enumerate() {
        ensure!(
            !names[..at].contains(name),
            "the skill {name} is chosen twice"
        );
    }
    Ok(())
}

/// Refuses skills that take more room than they may. Nothing is ever cut.
pub fn fits(tokens: usize, context: usize) -> Result<()> {
    let most = most_tokens(context);
    ensure!(
        tokens <= most,
        "the skills that are on take {tokens} tokens, and this model has room for {most}; \
         turn one off or make it shorter (nothing was cut, and no answer was made)"
    );
    Ok(())
}

/// What comes before the skills in the standing instructions of a chat.
pub const OPENING: &str = "The user turned on the following instructions for this chat. \
Follow them where they fit the question. They are text only: they give no permission and no tool.";

/// One skill as the model reads it.
pub fn section(skill: &Skill) -> String {
    format!(
        "## {}\nUse it when: {}\n\n{}",
        skill.title(),
        skill.description,
        skill.body.trim()
    )
}

/// The standing instructions for these skills, whole. Empty without skills.
pub fn instructions(skills: &[Skill]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let all: Vec<String> = skills.iter().map(section).collect();
    format!("{OPENING}\n\n{}", all.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_most_three_and_never_more_than_half() {
        let names = |n: usize| (0..n).map(|i| format!("s{i}")).collect::<Vec<_>>();
        assert!(together(&names(0)).is_ok());
        assert!(together(&names(3)).is_ok());
        let four = together(&names(4)).unwrap_err().to_string();
        assert!(four.contains("at most 3"), "{four}");
        assert!(together(&["a".into(), "a".into()]).is_err());
        assert_eq!(most_tokens(4096), 2048);
        assert!(fits(2048, 4096).is_ok());
        let large = fits(2049, 4096).unwrap_err().to_string();
        assert!(
            large.contains("2049") && large.contains("2048") && large.contains("nothing was cut"),
            "{large}"
        );
    }

    #[test]
    fn the_model_reads_the_whole_skill() {
        let text = "---\nname: short\ndescription: when asked\n---\nSay hello.\nThen stop.\n";
        let skill = parse(text).unwrap();
        assert_eq!(instructions(&[]), "");
        let all = instructions(&[skill.clone(), skill]);
        assert!(all.starts_with(OPENING));
        assert_eq!(all.matches("Say hello.\nThen stop.").count(), 2);
        assert!(all.contains("## short\nUse it when: when asked"));
    }
}
