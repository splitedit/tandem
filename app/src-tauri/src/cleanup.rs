//! Takes the ums and stumbles out of what you said before Tandem acts on it: filler sounds
//! ("um", "uh", "er"), "you know," and "like," used as fillers, a word said twice by accident
//! ("the the"), and everything before "scratch that".
const FILLERS: &[&str] = &["um", "umm", "uh", "uhh", "uhm", "er", "erm", "ah", "ahh", "eh", "hmm", "hm", "mm", "mmm", "mhm"];

/// Words that can be said twice on purpose ("that that", "had had").
const DOUBLE_OK: &[&str] = &["that", "had", "is", "very", "so", "no", "bye", "ha"];

fn bare(w: &str) -> String {
    w.chars()
        .filter(|c| c.is_alphanumeric() || *c == '\'')
        .collect::<String>()
        .to_lowercase()
}

pub fn clean(text: &str) -> String {
    // "open Chrome, scratch that, open Edge" keeps only "open Edge".
    let lower = text.to_ascii_lowercase();
    let start = lower.rfind("scratch that").map(|i| i + "scratch that".len()).unwrap_or(0);
    let text = text.get(start..).unwrap_or(text);
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        let b = bare(w);
        if FILLERS.contains(&b.as_str()) {
            i += 1;
            continue;
        }
        // "you know," as a filler (with its comma), never "do you know where..."
        if b == "you" && words.get(i + 1).is_some_and(|n| bare(n) == "know" && n.ends_with(',')) {
            i += 2;
            continue;
        }
        if b == "like" && w.ends_with(',') {
            i += 1;
            continue;
        }
        // The same word twice in a row by accident.
        if let Some(prev) = out.last() {
            if !b.is_empty() && bare(prev) == b && b.chars().all(char::is_alphabetic) && !DOUBLE_OK.contains(&b.as_str()) {
                i += 1;
                continue;
            }
        }
        out.push(w);
        i += 1;
    }
    let joined = out.join(" ").replace(" ,", ",").replace(",,", ",");
    // Your own words first ("n eight n" -> "n8n", "any ten" -> "n8n" once taught).
    let joined = crate::vocab::apply(&joined);
    let joined = join_spelled(&joined);
    let joined = fix_sites(&joined);
    joined
        .trim_start_matches(|c: char| c == ',' || c == '.' || c.is_whitespace())
        .trim()
        .to_string()
}

/// A word spelled out letter by letter ("j o i n g l i t c h") is one word: "joinglitch". Three or
/// more single letters in a row count; a full stop or comma after a letter still belongs to it.
pub fn join_spelled(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let letter = |w: &str| {
        let core: Vec<char> = w.trim_end_matches(['.', ',', '!', '?', '-']).chars().collect();
        core.len() == 1 && core[0].is_alphabetic()
    };
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let mut j = i;
        while j < words.len() && letter(words[j]) {
            j += 1;
            // A letter that ends a sentence ends the spelling.
            if words[j - 1].ends_with(['.', '!', '?']) {
                break;
            }
        }
        if j - i >= 3 {
            let mut w: String = words[i..j].iter().map(|w| w.trim_end_matches(['.', ',', '!', '?', '-']).to_lowercase()).collect();
            if let Some(p) = words[j - 1].chars().last().filter(|c| matches!(c, '.' | ',' | '!' | '?')) {
                w.push(p);
            }
            out.push(w);
            i = j;
        } else {
            out.push(words[i].to_string());
            i += 1;
        }
    }
    out.join(" ")
}

/// Site names the speech service often splits: "you tube" and, after "open", "search", "on" or "go
/// to", "you to" are YouTube.
fn fix_sites(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let a = bare(words[i]);
        let b = words.get(i + 1).map(|w| bare(w)).unwrap_or_default();
        let before = out.last().map(|w| bare(w)).unwrap_or_default();
        let after_verb = matches!(before.as_str(), "open" | "search" | "on" | "to" | "in" | "searching" | "google");
        if a == "you" && (b == "tube" || b == "tubes" || (b == "to" && after_verb)) {
            let tail: String = words[i + 1].chars().rev().take_while(|c| matches!(c, '.' | ',' | '!' | '?')).collect();
            out.push(format!("YouTube{tail}"));
            i += 2;
            continue;
        }
        out.push(words[i].to_string());
        i += 1;
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn takes_out_fillers() {
        assert_eq!(clean("Um, open Notepad"), "open Notepad");
        assert_eq!(clean("open uh the the Notepad app"), "open the Notepad app");
        assert_eq!(clean("type, you know, hello"), "type, hello");
        assert_eq!(clean("open Chrome, scratch that, open Edge"), "open Edge");
        assert_eq!(clean("do you know where my files are"), "do you know where my files are");
        assert_eq!(clean("I know that that works"), "I know that that works");
        assert_eq!(clean("Search join glitch, j o i n g l i t c h. N"), "Search join glitch, joinglitch. N");
        assert_eq!(clean("I am a big fan"), "I am a big fan");
        assert_eq!(clean("And search you to"), "And search YouTube");
        assert_eq!(clean("open you tube."), "open YouTube.");
        assert_eq!(clean("I want you to open it"), "I want you to open it");
    }
}
