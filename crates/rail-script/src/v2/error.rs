//! Script errors with a line, a column, a caret under the problem and an
//! optional suggestion ("did you mean ...?").

use std::fmt;

/// 1-based line and column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, PartialOrd, Ord)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
}

impl Pos {
    pub const fn new(line: u32, col: u32) -> Pos {
        Pos { line, col }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScriptError {
    pub pos: Pos,
    pub message: String,
    /// A likely fix, e.g. "did you mean 'speed'?".
    pub hint: Option<String>,
}

impl ScriptError {
    pub fn new(pos: Pos, message: impl Into<String>) -> ScriptError {
        ScriptError { pos, message: message.into(), hint: None }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> ScriptError {
        self.hint = Some(hint.into());
        self
    }

    /// One line: `file:line:col: message — hint`.
    pub fn short(&self, file: &str) -> String {
        match &self.hint {
            Some(h) => format!("{file}:{}:{}: {} — {h}", self.pos.line, self.pos.col, self.message),
            None => format!("{file}:{}:{}: {}", self.pos.line, self.pos.col, self.message),
        }
    }

    /// The short line, then the source line and a `^` under the column.
    pub fn render(&self, file: &str, src: &str) -> String {
        let mut s = self.short(file);
        if let Some(line) = src.lines().nth(self.pos.line.saturating_sub(1) as usize) {
            let shown = line.replace('\t', "    ");
            let tabs_before = line.chars().take(self.pos.col.saturating_sub(1) as usize).filter(|c| *c == '\t').count();
            let col = self.pos.col.saturating_sub(1) as usize + tabs_before * 3;
            s.push_str(&format!("\n    {shown}\n    {}^", " ".repeat(col)));
        }
        s
    }
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.pos.line, self.pos.col, self.message)?;
        if let Some(h) = &self.hint {
            write!(f, " — {h}")?;
        }
        Ok(())
    }
}

/// Edit distance, for "did you mean" suggestions.
pub fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = usize::from(!a[i - 1].eq_ignore_ascii_case(&b[j - 1]));
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// The closest candidate to `name`, if it is close enough to be a typo.
pub fn suggest<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let limit = (name.chars().count() / 3).clamp(1, 3);
    candidates
        .into_iter()
        .filter(|c| *c != name)
        .map(|c| (distance(name, c), c))
        .filter(|(d, _)| *d <= limit)
        .min_by_key(|(d, c)| (*d, c.len()))
        .map(|(_, c)| format!("did you mean '{c}'?"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_points_at_the_column() {
        let e = ScriptError::new(Pos::new(2, 7), "unknown name 'sped'").with_hint("did you mean 'speed'?");
        let r = e.render("a.rail", "var speed = 1\nprint(sped)\n");
        assert_eq!(r, "a.rail:2:7: unknown name 'sped' — did you mean 'speed'?\n    print(sped)\n          ^");
    }

    #[test]
    fn suggestions() {
        assert_eq!(suggest("sped", ["speed", "spin", "position"]).as_deref(), Some("did you mean 'speed'?"));
        assert_eq!(suggest("positon", ["position", "rotation"]).as_deref(), Some("did you mean 'position'?"));
        assert_eq!(suggest("xyz", ["position"]), None);
        assert_eq!(distance("kitten", "sitting"), 3);
    }
}
