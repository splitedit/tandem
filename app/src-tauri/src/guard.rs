// A second pair of eyes on an agent: it notices when the agent is going round in circles and says so
// in the next step's history, so the AI changes what it does instead of trying the same thing again.
// It never stops anything by itself. It only writes a warning that gets stronger the longer it goes on.
//
// What it watches:
//  - actions that changed nothing on the screen (counted in a row),
//  - coming back to a screen it has already been on (A, then B, then A again),
//  - the same move again and again.
use std::collections::HashMap;

#[derive(Default)]
pub struct Guard {
    /// Actions in a row that changed nothing at all.
    stagnant: u32,
    /// How many times each screen has been arrived at.
    visits: HashMap<u64, u32>,
    last_key: Option<u64>,
    /// The last few moves (kind, keys, text, label), to spot the same one again and again.
    recent: Vec<String>,
    /// A warning waiting to be added to the history.
    note: Option<String>,
}

impl Guard {
    pub fn new() -> Self {
        Self::default()
    }

    /// The screen as it is now, whether or not an action led to it. Called every step, so the first
    /// screen counts as visited and a later return to it can be noticed.
    pub fn seen(&mut self, key: u64) {
        if self.last_key != Some(key) {
            *self.visits.entry(key).or_insert(0) += 1;
            self.last_key = Some(key);
        }
    }

    /// An action that was meant to change something has been made and the screen read again.
    /// `changed` is whether anything at all is different (controls, window, or the picture).
    pub fn after(&mut self, kind: &str, key: u64, changed: bool) {
        let before = self.visits.get(&key).copied().unwrap_or(0);
        let arrived_again = self.last_key != Some(key) && before >= 1;
        self.seen(key);
        if changed {
            self.stagnant = 0;
        } else {
            self.stagnant += 1;
        }
        // Scrolling up and down over the same page is normal reading, not going in circles.
        let reading = matches!(kind, "scroll");
        let mut parts: Vec<String> = Vec::new();
        match self.stagnant {
            0 | 1 => {}
            2 => parts.push(
                "your last 2 actions changed nothing on the screen. Check the screenshot with a look action, then try a different control or a keyboard shortcut".into(),
            ),
            3 | 4 => parts.push(format!(
                "{} actions in a row changed nothing. What you are doing is not working. Do something different: another control, a menu, a keyboard shortcut, or a different way to reach the goal",
                self.stagnant
            )),
            n => parts.push(format!(
                "STUCK: {n} actions in a row changed nothing. Stop repeating yourself. Either try a completely different approach, or finish with fail and say what is blocking you"
            )),
        }
        if arrived_again && !reading {
            let n = self.visits.get(&key).copied().unwrap_or(0);
            if n == 2 {
                parts.push("you are back on a screen you were on before, so you may be going round in a circle. Try something new instead of repeating the same steps".into());
            } else if n >= 3 {
                parts.push(format!(
                    "this is the {} time you are back on this same screen. You are stuck in a loop. Stop and think of a completely different way, or finish with fail and say what is blocking you",
                    ordinal(n)
                ));
            }
        }
        if !parts.is_empty() {
            self.note = Some(parts.join(". Also: "));
        }
    }

    /// A move the AI has just chosen. The same move three times in the last eight steps gets a warning.
    pub fn chose(&mut self, coarse: &str, plain: bool) {
        if !plain {
            return;
        }
        let n = self.recent.iter().filter(|c| c.as_str() == coarse).count() + 1;
        self.recent.push(coarse.to_string());
        if self.recent.len() > 8 {
            self.recent.remove(0);
        }
        if n >= 3 {
            let w = format!(
                "you have now made this same move {n} times in the last few steps. Repeating it will not give a different result: change your approach"
            );
            self.note = Some(match self.note.take() {
                Some(old) => format!("{old}. Also: {w}"),
                None => w,
            });
        }
    }

    /// The warning to add to the history, if there is one. Taken once.
    pub fn take(&mut self) -> Option<String> {
        self.note.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_when_things_change() {
        let mut g = Guard::new();
        g.seen(1);
        g.after("click", 2, true);
        g.after("click", 3, true);
        assert!(g.take().is_none());
    }

    #[test]
    fn stagnation_escalates() {
        let mut g = Guard::new();
        g.seen(1);
        g.after("click", 1, false);
        assert!(g.take().is_none());
        g.after("click", 1, false);
        assert!(g.take().unwrap().contains("last 2 actions"));
        g.after("click", 1, false);
        assert!(g.take().unwrap().contains("3 actions in a row"));
        g.after("click", 1, false);
        g.take();
        g.after("click", 1, false);
        assert!(g.take().unwrap().contains("STUCK"));
        // Something changes: the count starts over.
        g.after("click", 9, true);
        assert!(g.take().is_none());
    }

    #[test]
    fn spots_a_return_to_an_earlier_screen() {
        let mut g = Guard::new();
        g.seen(1); // A
        g.after("click", 2, true); // B
        assert!(g.take().is_none());
        g.after("click", 1, true); // A again
        assert!(g.take().unwrap().contains("back on a screen"));
        g.after("click", 2, true); // B again
        assert!(g.take().unwrap().contains("back on a screen"));
    }

    #[test]
    fn third_visit_is_the_strong_warning() {
        let mut g = Guard::new();
        g.seen(1);
        g.after("click", 2, true);
        g.after("click", 1, true);
        g.take();
        g.after("click", 2, true);
        g.take();
        g.after("click", 1, true);
        assert!(g.take().unwrap().contains("stuck in a loop"));
    }

    #[test]
    fn scrolling_back_is_not_a_circle() {
        let mut g = Guard::new();
        g.seen(1);
        g.after("scroll", 2, true);
        g.after("scroll", 1, true);
        assert!(g.take().is_none());
    }

    #[test]
    fn same_screen_twice_in_a_row_is_not_a_return() {
        let mut g = Guard::new();
        g.seen(1);
        g.after("click", 1, true); // the picture changed but the controls did not
        assert!(g.take().is_none());
    }

    #[test]
    fn repeated_move_is_flagged_on_the_third() {
        let mut g = Guard::new();
        g.chose("click|||Compose", true);
        g.chose("click|||Compose", true);
        assert!(g.take().is_none());
        g.chose("click|||Compose", true);
        assert!(g.take().unwrap().contains("3 times"));
    }

    #[test]
    fn looking_and_waiting_do_not_count_as_repeats() {
        let mut g = Guard::new();
        for _ in 0..5 {
            g.chose("look|||", false);
        }
        assert!(g.take().is_none());
    }
}

/// 3 -> "3rd", 4 -> "4th", 11 -> "11th", 22 -> "22nd".
fn ordinal(n: u32) -> String {
    let suffix = match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}
