//! Your own words: names and terms the speech service doesn't know ("n8n", a client's name, a
//! product). They are sent to the speech service as words to listen out for (keyterms), and what was
//! heard is corrected to how you write them ("n eight n" becomes "n8n").
//!
//! Words come from three places:
//! - you teach them out loud: "remember the word n8n", "n8n is spelled n 8 n", "when I say any ten I
//!   mean n8n";
//! - words you type to Tandem with digits or capitals inside them (n8n, CapCut, iPhone);
//! - spelling: a word you spell letter by letter is joined back into one word.
//!
//! They are kept in %APPDATA%\Tandem\words.json, which you can also edit by hand.
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Word {
    /// How you write it ("n8n").
    pub write: String,
    /// How the speech service may hear it ("n eight n", "any ten").
    #[serde(default)]
    pub say: Vec<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct Store {
    #[serde(default)]
    words: Vec<Word>,
}

static WORDS: Mutex<Option<Vec<Word>>> = Mutex::new(None);
const MAX_WORDS: usize = 300;

fn file() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Tandem").join("words.json"))
}

fn with_words<T>(f: impl FnOnce(&mut Vec<Word>) -> T) -> Option<T> {
    let mut g = WORDS.lock().ok()?;
    if g.is_none() {
        let loaded: Store = file()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        *g = Some(loaded.words);
    }
    g.as_mut().map(f)
}

fn save(words: &[Word]) {
    if let Some(p) = file() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let s = Store { words: words.to_vec() };
        if let Ok(t) = serde_json::to_string_pretty(&s) {
            let _ = std::fs::write(p, t);
        }
    }
}

/// Adds (or updates) a word; `say` is how it may be heard. Newest words go first.
pub fn add(write: &str, say: Option<&str>) -> bool {
    let write = write.trim().trim_matches(|c: char| matches!(c, '.' | ',' | '!' | '?' | '"' | '\'')).to_string();
    if write.chars().count() < 2 || write.chars().count() > 40 || write.contains('\n') {
        return false;
    }
    let say = say.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&write));
    with_words(|words| {
        let mut w = match words.iter().position(|x| x.write.eq_ignore_ascii_case(&write)) {
            Some(i) => words.remove(i),
            None => Word { write: write.clone(), say: Vec::new() },
        };
        w.write = write.clone();
        if let Some(s) = say {
            if !w.say.contains(&s) {
                w.say.push(s);
            }
        }
        words.insert(0, w);
        words.truncate(MAX_WORDS);
        save(words);
        true
    })
    .unwrap_or(false)
}

/// The words for the speech service to listen out for, newest first.
pub fn keyterms(n: usize) -> Vec<String> {
    with_words(|w| w.iter().map(|x| x.write.clone()).filter(|x| x.len() >= 2 && x.len() <= 40).take(n).collect()).unwrap_or_default()
}

const NUMBERS: [(&str, char); 10] = [
    ("zero", '0'),
    ("one", '1'),
    ("two", '2'),
    ("three", '3'),
    ("four", '4'),
    ("five", '5'),
    ("six", '6'),
    ("seven", '7'),
    ("eight", '8'),
    ("nine", '9'),
];

/// One spelled token as its character: "n" -> 'n', "eight" -> '8', "8" -> '8', "dot" -> '.'.
fn spelled_char(tok: &str) -> Option<char> {
    let t = tok.trim_matches(|c: char| matches!(c, ',' | '.' | '!' | '?' | '-')).to_lowercase();
    let mut cs = t.chars();
    match (cs.next(), cs.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => return Some(c),
        _ => {}
    }
    if let Some((_, d)) = NUMBERS.iter().find(|(w, _)| *w == t) {
        return Some(*d);
    }
    match t.as_str() {
        "dot" | "point" => Some('.'),
        "dash" | "hyphen" => Some('-'),
        "underscore" => Some('_'),
        _ => None,
    }
}

/// "n 8 n", "n eight n", "N, 8, N" -> "n8n". None when the words aren't all spelled characters.
pub fn spell_join(s: &str) -> Option<String> {
    let toks: Vec<&str> = s.split_whitespace().collect();
    if toks.len() < 2 {
        return None;
    }
    let mut out = String::new();
    let mut capital = false;
    for t in toks {
        let lt = t.to_lowercase();
        if lt == "capital" || lt == "uppercase" || lt == "big" {
            capital = true;
            continue;
        }
        let c = spelled_char(t)?;
        out.push(if capital { c.to_ascii_uppercase() } else { c });
        capital = false;
    }
    (out.chars().count() >= 2).then_some(out)
}

/// A word as said in a teaching sentence: joined when spelled out, else as said.
fn word_of(s: &str) -> String {
    let s = s.trim().trim_matches(|c: char| matches!(c, '.' | ',' | '!' | '?' | '"' | '\'' | ':')).trim();
    spell_join(s).unwrap_or_else(|| s.to_string())
}

/// "remember the word n8n", "n8n is spelled n 8 n", "when I say any ten I mean n8n": the word is
/// learned and the reply to say. None when the sentence isn't teaching a word.
pub fn teach(cmd: &str) -> Option<String> {
    let t = cmd.trim().trim_end_matches(['.', '!', '?']).trim();
    let l = t.to_lowercase();
    if l.len() != t.len() {
        return None;
    }
    // "when I say X, I mean Y" / "when I say X write Y"
    if let Some(rest) = l.strip_prefix("when i say ") {
        for sep in [", i mean ", " i mean ", ", write ", " write ", ", type ", " type ", ", spell it ", " spell it "] {
            if let Some((said, meant)) = rest.split_once(sep) {
                let meant_orig = &t[t.len() - meant.len()..];
                let w = word_of(meant_orig);
                if add(&w, Some(said.trim().trim_matches(','))) {
                    return Some(format!("Got it. When you say {}, I'll write {w}.", said.trim().trim_matches(',')));
                }
            }
        }
    }
    // "X is spelled A B C" / "the word X is spelled A B C" / "spell X as A B C"
    for sep in [" is spelled ", " is spelt ", " is written "] {
        if let Some(i) = l.find(sep) {
            let said = l[..i].trim_start_matches("the word ").trim_start_matches("the name ").trim();
            let spelled = &t[i + sep.len()..];
            let w = word_of(spelled);
            if !said.is_empty() && said.split_whitespace().count() <= 4 && add(&w, Some(said)) {
                return Some(format!("Got it, {w}."));
            }
        }
    }
    if let Some(rest) = l.strip_prefix("spell ") {
        if let Some((said, spelled)) = rest.split_once(" as ") {
            let w = word_of(&t[t.len() - spelled.len()..]);
            if add(&w, Some(said.trim())) {
                return Some(format!("Got it, {w}."));
            }
        }
    }
    // "remember the word X", "add the word X", "learn the word X", "add X to my words"
    for lead in ["remember the word ", "add the word ", "learn the word ", "save the word ", "remember the name ", "learn the name ", "add the name "] {
        if l.starts_with(lead) {
            let w = word_of(&t[lead.len()..]);
            if add(&w, None) {
                return Some(format!("Got it. I'll listen for {w}."));
            }
        }
    }
    for tail in [" to my words", " to your words", " to my vocabulary", " to your vocabulary", " to the word list"] {
        if l.starts_with("add ") && l.ends_with(tail) && t.len() > 4 + tail.len() {
            let w = word_of(&t[4..t.len() - tail.len()]);
            if add(&w, None) {
                return Some(format!("Got it. I'll listen for {w}."));
            }
        }
    }
    None
}

/// Words you typed that the speech service would get wrong (digits or capitals inside a word, like
/// n8n, CapCut, iPhone) are kept as your words.
pub fn learn_typed(text: &str) {
    for raw in text.split_whitespace() {
        let w = raw.trim_matches(|c: char| !c.is_alphanumeric());
        let n = w.chars().count();
        if !(3..=30).contains(&n) || w.contains("://") || w.contains('.') {
            continue;
        }
        let letters = w.chars().filter(|c| c.is_alphabetic()).count();
        let digits = w.chars().filter(|c| c.is_ascii_digit()).count();
        let inner_cap = w.chars().skip(1).any(|c| c.is_uppercase()) && w.chars().any(|c| c.is_lowercase());
        let mixed = letters > 0 && digits > 0;
        if mixed || inner_cap {
            let known = with_words(|ws| ws.iter().any(|x| x.write == w)).unwrap_or(true);
            if !known {
                add(w, None);
            }
        }
    }
}

/// What was heard, written your way: taught spellings replace how they were heard, and a known word
/// spelled out letter by letter ("n eight n") is joined back ("n8n").
pub fn apply(text: &str) -> String {
    let words = with_words(|w| w.clone()).unwrap_or_default();
    if words.is_empty() {
        return text.to_string();
    }
    let mut out = text.to_string();
    for w in &words {
        for s in &w.say {
            out = replace_words(&out, s, &w.write);
        }
    }
    // Spelled-out runs that make a known word.
    let toks: Vec<&str> = out.split_whitespace().collect();
    let mut res: Vec<String> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let mut best: Option<(usize, String)> = None;
        let mut j = i;
        let mut built = String::new();
        while j < toks.len() && j - i < 20 {
            match spelled_char(toks[j]) {
                Some(c) => built.push(c),
                None => break,
            }
            j += 1;
            if j - i >= 2 {
                if let Some(k) = words.iter().find(|w| w.write.eq_ignore_ascii_case(&built)) {
                    best = Some((j, k.write.clone()));
                }
            }
        }
        match best {
            Some((end, w)) => {
                // Keep punctuation that ended the last spelled token.
                let tail: String = toks[end - 1].chars().rev().take_while(|c| matches!(c, ',' | '.' | '!' | '?')).collect();
                res.push(format!("{w}{tail}"));
                i = end;
            }
            None => {
                res.push(toks[i].to_string());
                i += 1;
            }
        }
    }
    res.join(" ")
}

/// Replaces `from` (whole words, any case) with `to`.
fn replace_words(text: &str, from: &str, to: &str) -> String {
    let f = from.trim().to_lowercase();
    if f.is_empty() {
        return text.to_string();
    }
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return text.to_string();
    }
    let mut out = String::new();
    let mut at = 0;
    while let Some(k) = lower[at..].find(&f) {
        let s = at + k;
        let e = s + f.len();
        let before_ok = s == 0 || !lower[..s].chars().last().is_some_and(|c| c.is_alphanumeric());
        let after_ok = e >= lower.len() || !lower[e..].chars().next().is_some_and(|c| c.is_alphanumeric());
        out.push_str(&text[at..s]);
        if before_ok && after_ok {
            out.push_str(to);
        } else {
            out.push_str(&text[s..e]);
        }
        at = e;
    }
    out.push_str(&text[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_spelling() {
        assert_eq!(spell_join("n eight n").as_deref(), Some("n8n"));
        assert_eq!(spell_join("N, 8, N.").as_deref(), Some("n8n"));
        assert_eq!(spell_join("capital c a p").as_deref(), Some("Cap"));
        assert!(spell_join("open chrome").is_none());
    }

    #[test]
    fn replaces_whole_words() {
        assert_eq!(replace_words("open any ten now", "any ten", "n8n"), "open n8n now");
        assert_eq!(replace_words("company tense", "any ten", "n8n"), "company tense");
    }
}
