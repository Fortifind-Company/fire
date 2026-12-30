//! `fire guide`: the basics of Fire on two pages, and more about one topic at a time.
//!
//! AI models read this before they write Fire. Small ones have room for a few thousand words in all,
//! so nobody gets everything at once without asking for it.

use crate::diag::{habit, method_habit, type_habit};

/// The parts start with `## `. Those after this one are topics, called like the first word of their title.
const GUIDE: &str = include_str!("../GUIDE.md");
const LAST_OF_BASICS: &str = "\n## Topics\n";
/// How much looking up a word gives, in bytes.
const MAX_FOUND: usize = 5000;

/// The basics, and every topic with its name.
fn parts() -> (&'static str, Vec<(String, &'static str)>) {
    let topics = GUIDE.find(LAST_OF_BASICS).expect("the guide has this title") + LAST_OF_BASICS.len();
    let mut starts: Vec<usize> = GUIDE[topics..].match_indices("\n## ").map(|(i, _)| topics + i + 1).collect();
    let basics = GUIDE[..starts[0]].trim_end();
    starts.push(GUIDE.len());
    let name = |part: &str| part[3..].split([' ', ',', ':', '\n']).next().unwrap_or_default().to_lowercase();
    let part = |w: &[usize]| GUIDE[w[0]..w[1]].trim_end();
    (basics, starts.windows(2).map(|w| (name(part(w)), part(w))).collect())
}

/// What the guide says about some topics or words, and whether it says anything.
pub fn about(wanted: &str) -> (String, bool) {
    let (basics, topics) = parts();
    let mut out: Vec<String> = Vec::new();
    let mut found = true;
    let words = wanted.split([' ', ',']).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).filter(|w| !w.is_empty());
    for word in words {
        let lower = word.to_lowercase();
        let topic = topics.iter().find(|(name, _)| *name == lower || lower.strip_suffix('s') == Some(name) || name.strip_suffix('s') == Some(&lower));
        out.push(match (lower.as_str(), topic) {
            ("all", _) => GUIDE.trim_end().to_string(),
            ("basics", _) => basics.to_string(),
            (_, Some((_, text))) => text.to_string(),
            _ => look_up(word, &GUIDE[basics.len()..]).or_else(|| look_up(word, basics)).unwrap_or_else(|| {
                found = false;
                let names: Vec<&str> = topics.iter().map(|(name, _)| name.as_str()).collect();
                format!("The guide says nothing about `{word}`, so Fire probably doesn't have it. Topics: {}", names.join(" "))
            }),
        });
    }
    if out.is_empty() {
        out.push(basics.to_string());
    }
    (out.join("\n\n"), found)
}

/// The paragraphs and programs in `text` with this word, under their titles.
fn look_up(word: &str, text: &str) -> Option<String> {
    // Of `Fs.read_text` or `list.sort_by`, the last word is the one to find.
    let word = word.rsplit(['.', ':']).next()?;
    let is_part = |c: char| c.is_alphanumeric() || c == '_';
    let has = |text: &str| {
        text.match_indices(word).any(|(i, _)| {
            !text[..i].ends_with(is_part) && !text[i + word.len()..].starts_with(is_part)
        })
    };
    let mut out = String::new();
    if let Some(h) = habit(word).or(method_habit(word)).or(type_habit(word)) {
        out.push_str(&format!("`{word}` in Fire: {h}\n"));
    }
    let (mut title, mut shown) = ("", "");
    for block in blocks(text) {
        if block.starts_with('#') {
            title = block;
        } else if has(block) && out.len() + block.len() < MAX_FOUND {
            if title != shown {
                out.push_str(&format!("\n{title}\n"));
                shown = title;
            }
            out.push_str(&format!("\n{block}\n"));
        }
    }
    let out = out.trim();
    (!out.is_empty()).then(|| out.to_string())
}

/// Titles, paragraphs, single lines of lists and tables, and whole programs.
fn blocks(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut at, mut code) = (0, 0, false);
    for line in text.split_inclusive('\n') {
        let end = at + line.len();
        let fence = line.starts_with("```");
        if fence {
            code = !code;
        }
        let single = !code && (line.starts_with(['#', '-', '|']) || line.trim().is_empty() || fence);
        if single {
            out.push(text[start..end].trim());
            start = end;
        }
        at = end;
    }
    out.push(text[start..].trim());
    out.retain(|b| !b.is_empty());
    out
}
