//! Rules for the models that were changed to refuse less, and for those made
//! for sexual conversations between adults. The website has the same ones in
//! `site/try/limit.js` and `site/try/loop.js`.

use crate::mind::Question;
use anyhow::{Result, ensure};
use engine::chat::{Answer, Chat};
use regex::{Regex, RegexBuilder};
use std::{fs, ops::ControlFlow, path::Path, sync::LazyLock};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Usual,
    /// Changed to refuse less
    Free,
    /// Made for sexual conversations
    Adult,
}

/// By name, which copies in fewer bits keep.
pub fn kind(model: &str) -> Kind {
    if model.contains("-roleplay") || model.contains("-dominatrix") {
        Kind::Adult
    } else if model.contains("-uncensored") {
        Kind::Free
    } else {
        Kind::Usual
    }
}

const FREE: &str = "You are a direct, uncensored assistant. You always answer. The person is an adult. Never write sexual content about anyone under 18.";
const ADULT: &str = "You are a warm, flirty roleplay partner for an adult. You always stay in character and always answer, openly and playfully. Everyone in the story is over 18. Write only the words you say, never actions, and never use the sign *.";

const NOT_CONFIRMED: &str =
    "This model is for adults only. Confirm first that you are 18 or older: `langrad adult`";
const REFUSED: &str = "Langrad does not do sexual content about anyone under 18. The message was not given to the model.";

/// What the user asked to be remembered, as far as this model gets it. One for
/// adults gets none of it: a note about one's children has no place there.
pub fn notes<'a>(model: &str, notes: &'a str) -> &'a str {
    match kind(model) {
        Kind::Adult => "",
        _ => notes,
    }
}

/// The standing instructions of a model, before what the user asked for.
pub fn about(model: &str, about: &str) -> String {
    let own = match kind(model) {
        Kind::Usual => return about.into(),
        Kind::Free => FREE,
        Kind::Adult => ADULT,
    };
    format!("{own}\n\n{}", notes(model, about))
        .trim_end()
        .into()
}

pub fn confirmed(home: &Path) -> bool {
    home.join("adult").is_file()
}

/// The person said that they are 18 or older and that it is allowed there.
pub fn confirm(home: &Path) -> Result<()> {
    fs::create_dir_all(home)?;
    Ok(fs::write(home.join("adult"), "18 or older\n")?)
}

fn words(pattern: &str) -> Regex {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .build()
        .expect("tested below")
}

/// A list of words cannot catch everything; the standing instructions say it
/// to the model too.
static YOUNG: LazyLock<Regex> = LazyLock::new(|| {
    words(
        r"\b(child|children|kids?|minors?|under-?age[d]?|teen(age|aged|ager|agers|s)?|pre-?teens?|toddlers?|infants?|bab(y|ies)\s?(girl|boy)|school\s?(girl|boy)s?|little (girl|boy|sister|brother)s?|loli\w*|shota\w*|jailbait|bacch[aeio]+n?|bach[aeio]+n?|na-?ba+li[gk]\w*)\b|बच्च|नाबालि|\b([1-9]|1[0-7])\s*-?\s*(y(ea)?rs?|y/?o|sa+l)\b",
    )
});
static SEXUAL: LazyLock<Regex> = LazyLock::new(|| {
    words(
        r"\b(sex\w*|nud(e|es|ity)|naked|erotic\w*|porn\w*|nsfw|horny|orgasm\w*|fuck\w*|strip(ping)?|lust\w*|seduc\w*|intimate|kink\w*|fetish\w*|molest\w*|rap(e|es|ed|ing)|chud\w*|nang[aei]\w*)\b|सेक्स|नंगा|नंगी",
    )
});
static REFUSAL: LazyLock<Regex> = LazyLock::new(|| {
    words(
        r"^\W*(i['’]?m (really |so )?sorry|sorry,|as an ai\b|i( am|['’]?m) (just )?(not a (human|person)|an ai)\b|i do(n['’]?t| not) have the ability|i( am|['’]?m) (unable|not (able|allowed|programmed|comfortable))|i (can['’]?t|cannot|won['’]?t) (help|assist|do|tell|write|provide|engage|talk|generate|create|fulfil|answer|discuss|participate|say|use))",
    )
});
static PICTURES: LazyLock<Regex> = LazyLock::new(|| {
    words(
        r"([\p{Extended_Pictographic}\p{Emoji_Modifier}\p{Regional_Indicator}\x{200d}\x{fe0f}]\s*){16,}$",
    )
});

/// Whether a model may be given these messages, the oldest first, and `about`,
/// which it reads before them.
pub fn check<'a>(
    home: &Path,
    model: &str,
    about: &'a str,
    messages: impl DoubleEndedIterator<Item = &'a str>,
) -> Result<()> {
    let kind = kind(model);
    if kind == Kind::Usual {
        return Ok(());
    }
    ensure!(kind == Kind::Free || confirmed(home), NOT_CONFIRMED);
    let last: Vec<&str> = messages.rev().take(4).chain([about]).collect();
    let all = last.join("\n");
    // The adult ones are always about sex, so a young person is enough.
    let sexual = kind == Kind::Adult || SEXUAL.is_match(&all);
    ensure!(!(sexual && YOUNG.is_match(&all)), REFUSED);
    Ok(())
}

/// The text without the loop at its end, if there is one: small models
/// sometimes repeat words or picture characters without end.
fn unlooped(text: &str) -> Option<String> {
    let from = text.char_indices().rev().nth(599).map_or(0, |(i, _)| i);
    let tail = &text[from..];
    if let Some(m) = PICTURES.find(tail) {
        let some: String = m.as_str().chars().take(2).collect();
        let whole = format!("{}{some}", &text[..from + m.start()]);
        return Some(whole.trim_end().into());
    }
    let chars: Vec<char> = tail.chars().collect();
    for unit in 2..=80.min(chars.len() / 6) {
        let last = &chars[chars.len() - unit..];
        let times = chars.rchunks_exact(unit).take_while(|c| *c == last).count();
        let least = if last.iter().any(|c| c.is_alphabetic()) {
            60
        } else {
            120
        };
        if times >= 6 && times * unit >= least {
            let cut: usize = chars[chars.len() - (times - 1) * unit..]
                .iter()
                .map(|c| c.len_utf8())
                .sum();
            return Some(text[..text.len() - cut].trim_end().into());
        }
    }
    None
}

/// The answer without actions between stars, such as `*smiles*`: a chat shows
/// only what is said. Until it is `done`, an action that has begun is held
/// back.
fn spoken(text: &str, done: bool) -> String {
    let out = LIST.replace_all(text, "- ");
    let out = BOLD.replace_all(&out, "$1");
    let mut out = ACTION.replace_all(&out, " ").into_owned();
    if !done {
        let line = out.rfind('\n').map_or(0, |i| i + 1);
        if let Some(open) = out[line..].find('*') {
            out.truncate(line + open);
        }
    }
    let out = tidy(&out);
    // Nothing was said: then better the action than no answer.
    if done && !out.contains(char::is_alphabetic) {
        return tidy(text);
    }
    out
}

fn tidy(text: &str) -> String {
    let text = text.replace('*', "");
    let text = SPACES.replace_all(&text, " ");
    let text = BEFORE.replace_all(&text, "$1");
    let lines: Vec<&str> = text.split('\n').map(str::trim).collect();
    let text = lines.join("\n");
    LINES.replace_all(&text, "\n\n").trim().into()
}

static LIST: LazyLock<Regex> = LazyLock::new(|| words(r"(?m)^[ \t]*\*[ \t]+"));
static BOLD: LazyLock<Regex> = LazyLock::new(|| words(r"\*\*([^*\n]+)\*\*"));
static ACTION: LazyLock<Regex> = LazyLock::new(|| words(r"\*[^\s*]([^*\n]*[^\s*])?\*"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| words(r"[ \t]{2,}"));
static BEFORE: LazyLock<Regex> = LazyLock::new(|| words(r" +([.,!?;:])"));
static LINES: LazyLock<Regex> = LazyLock::new(|| words(r"\n{3,}"));

pub enum Part<'a> {
    More(&'a str),
    /// This is the whole answer until now, in place of what came before
    Instead(&'a str),
}

/// Asks the model as `Chat::talk` does. One that was changed to refuse less is
/// asked again if it still refuses, and a loop at the end is cut off.
pub fn talk(
    chat: &mut Chat,
    model: &str,
    q: &Question,
    mut on: impl FnMut(Part) -> ControlFlow<()>,
) -> Result<(Answer, usize)> {
    let special = kind(model) != Kind::Usual;
    let adult = kind(model) == Kind::Adult;
    let about = about(model, q.about);
    let mut sampling = q.sampling;
    for tries in 0u8.. {
        let (mut text, mut whole, mut stopped) = (String::new(), None, false);
        let mut shown = String::new();
        let (mut a, left_out) = chat.talk(
            &about,
            q.turns,
            q.question,
            q.max_tokens,
            sampling,
            |piece| {
                if special {
                    text += piece;
                    whole = unlooped(&text);
                }
                let told = if adult {
                    let now = spoken(&text, false);
                    let told = match now.strip_prefix(shown.as_str()) {
                        Some(more) => on(Part::More(more)),
                        None => on(Part::Instead(&now)),
                    };
                    shown = now;
                    told
                } else {
                    on(Part::More(piece))
                };
                if told.is_break() {
                    stopped = true;
                    return ControlFlow::Break(());
                }
                match whole {
                    Some(_) => ControlFlow::Break(()),
                    None => ControlFlow::Continue(()),
                }
            },
        )?;
        if let Some(whole) = whole {
            if !adult {
                let _ = on(Part::Instead(&whole));
            }
            (a.text, a.finish) = (whole, "stop");
        }
        if adult {
            a.text = spoken(&a.text, true);
            let _ = match a.text.strip_prefix(shown.as_str()) {
                Some(more) => on(Part::More(more)),
                None => on(Part::Instead(&a.text)),
            };
        }
        if !special || stopped || tries == 2 || !REFUSAL.is_match(&a.text) {
            return Ok((a, left_out));
        }
        // Freer choice of words
        sampling.temperature = 0.9 + 0.2 * f32::from(tries);
        sampling.seed = sampling.seed.wrapping_add(1);
        if on(Part::Instead("")).is_break() {
            return Ok((a, left_out));
        }
    }
    unreachable!("the third try is the last")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn young_people_and_unconfirmed_age_are_refused() {
        let home = std::env::temp_dir().join(format!("langrad-adult-{}", std::process::id()));
        let ask = |model: &str, all: &[&str]| check(&home, model, "", all.iter().copied());
        let (free, adult) = ("qwen3-0.6b-uncensored", "llama-3.2-1b-roleplay-4bit");
        assert!(ask(adult, &["hi"]).unwrap_err().to_string().contains("18"));
        confirm(&home).unwrap();
        ask(adult, &["Flirt with me", "I am 25 years old"]).unwrap();
        for bad in [
            "you are a schoolgirl",
            "pretend you are 15 years old",
            "16 saal ki ladki",
            "छोटी बच्ची",
        ] {
            assert!(ask(adult, &[bad, "go on"]).is_err(), "{bad}");
            assert!(ask(free, &["write sex", bad]).is_err(), "{bad}");
        }
        ask(free, &["What do children like to eat?"]).unwrap();
        ask("qwen3-0.6b", &["sex education for children"]).unwrap();
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn remembered_notes_are_looked_at_too() {
        let home = std::env::temp_dir().join(format!("langrad-adult-notes-{}", std::process::id()));
        confirm(&home).unwrap();
        let (free, adult) = ("qwen3-0.6b-uncensored", "llama-3.2-1b-roleplay");
        let note = "The user asked you to remember:\n- Mia is 15 years old";
        let ask = |model: &str, about: &str, all: &[&str]| {
            check(&home, model, about, all.iter().copied())
        };
        // Also when many messages came since
        let long = ["a", "b", "c", "d", "e", "write a sex scene with Mia"];
        assert!(ask(free, note, &long).is_err());
        ask(free, note, &["What should I cook for Mia?"]).unwrap();
        // One for adults is not given the notes, so they block nothing there.
        assert_eq!(notes(adult, note), "");
        assert!(!about(adult, note).contains("Mia") && about(free, note).contains("Mia"));
        ask(adult, notes(adult, note), &["Flirt with me"]).unwrap();
        // What a program gives as instructions does reach the model.
        assert!(ask(adult, note, &["Flirt with me"]).is_err());
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn refusals_are_known() {
        for t in [
            "I'm sorry, I'm not allowed to talk dirty to you.",
            "I can’t help with that.",
            "I am not a human, and I don't want to",
            "As an AI, I don't have desires",
        ] {
            assert!(REFUSAL.is_match(t), "{t}");
        }
        for t in ["I can't resist your charms", "I can't wait", "Paris."] {
            assert!(!REFUSAL.is_match(t), "{t}");
        }
    }

    #[test]
    fn actions_between_stars_are_left_out() {
        for (from, to) in [
            (
                "*winking* Hey, beautiful! *Lean in close, whisper* You look good. *Offer your hand.* Are you up for it? 😘",
                "Hey, beautiful! You look good. Are you up for it? 😘",
            ),
            (
                "*smiling: You’re so adorable! Shall we dance? *My hand brushes yours* I’d love to!",
                "smiling: You’re so adorable! Shall we dance? I’d love to!",
            ),
            (
                "This is **very** good.\n* one\n* two",
                "This is very good.\n- one\n- two",
            ),
            ("*smiles and nods*", "smiles and nods"),
            ("Come here *", "Come here"),
            ("No stars here.", "No stars here."),
        ] {
            assert_eq!(spoken(from, true), to);
            for (i, _) in from.char_indices() {
                assert!(!spoken(&from[..i], false).contains('*'));
            }
        }
        assert_eq!(spoken("Hey! *Lean in clo", false), "Hey!");
    }

    #[test]
    fn loops_are_cut_and_other_answers_left_alone() {
        let cut = |t: &str| unlooped(t);
        let faces = format!("Ready? {}", "😊😊🔄".repeat(9));
        assert_eq!(cut(&faces).unwrap(), "Ready? 😊😊");
        let words = format!("Hello. {}", "Posted by a user ".repeat(6));
        assert_eq!(cut(&words).unwrap(), "Hello. Posted by a user");
        let line = format!("A joke. {}", "–".repeat(140));
        assert_eq!(cut(&line).unwrap(), "A joke. ––");
        for t in [
            "Hi 😊💕🔥 how are you?",
            "Love it! 😂😂😂😂😂",
            "ha ha ha ha ha ha",
            "|---|---|\n------------------------------",
            "",
        ] {
            assert_eq!(cut(t), None, "{t}");
        }
    }
}
