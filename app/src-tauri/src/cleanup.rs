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
    joined
        .trim_start_matches(|c: char| c == ',' || c == '.' || c.is_whitespace())
        .trim()
        .to_string()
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
    }
}
