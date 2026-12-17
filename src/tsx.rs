//! Reads the pages' TypeScript and JSX, for the tests that hold them to their rules (`i18n::pages_tests`, `finui::tests`):
//! the code without its comments, and every text in it with where it stands. Not a compiler: enough of the language to
//! tell a string from a comment, a division from a pattern and an element from a comparison.

use std::path::Path;

/// Where a text stands.
#[derive(Clone, Debug, PartialEq)]
pub enum At {
    /// An argument of a call: `t('nav.home')` is `Call("t", 0)`, the name as written (`document.querySelector`).
    Call(String, usize),
    /// An attribute of an element: `title="…"`, `title={…}`.
    Attribute(String),
    /// A property of an object: `{ label: '…' }`.
    Property(String),
    /// Between an element's tags.
    Child,
    Elsewhere,
}

#[derive(Clone, Debug)]
pub struct Text {
    /// As written; a template's holes are each `${}`, and what stands in them is read on its own.
    pub text: String,
    pub line: usize,
    pub at: At,
    /// Words straight between two tags, rather than a string.
    pub between_tags: bool,
    /// What a value is compared with, or a module's address: never shown.
    pub compared: bool,
}

pub struct Source {
    /// The code with its comments blanked out, line for line.
    pub code: String,
    pub texts: Vec<Text>,
}

/// What an open bracket belongs to.
struct Open {
    at: At,
    /// `(` around an expression alone: what is in it stands where the bracket does.
    through: bool,
}

#[derive(Clone, PartialEq)]
enum Last {
    /// Something a value may follow: an operator, an opening bracket, a keyword, the beginning.
    Nothing,
    /// A name, with what it is a member of (`a.b.c`).
    Name(String),
    Value,
}

const KEYWORDS: &[&str] = &["return", "typeof", "case", "in", "delete", "void", "throw", "new", "else", "do", "await", "yield", "default", "instanceof", "extends", "import"];

struct Reader {
    elements: bool,
    c: Vec<char>,
    i: usize,
    line: usize,
    code: String,
    texts: Vec<Text>,
}

/// Every TypeScript file under a folder, by its path in it, sorted.
pub fn files(dir: &Path) -> Vec<String> {
    let mut out = vec![];
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).unwrap_or_else(|e| panic!("{}: {e}", d.display())).flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else if p.extension().is_some_and(|x| x == "ts" || x == "tsx") {
                out.push(p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

/// `file` is its name: only a `.tsx` has elements, and in a `.ts` a `<T>` may begin a function.
pub fn read(file: &str, source: &str) -> Source {
    let mut r = Reader { elements: file.ends_with(".tsx"), c: source.chars().collect(), i: 0, line: 1, code: String::new(), texts: vec![] };
    while r.i < r.c.len() {
        r.script(At::Elsewhere);
    }
    Source { code: r.code, texts: r.texts }
}

fn named(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

impl Reader {
    fn peek(&self, ahead: usize) -> char {
        self.c.get(self.i + ahead).copied().unwrap_or('\0')
    }
    fn starts(&self, s: &str) -> bool {
        s.chars().enumerate().all(|(n, c)| self.peek(n) == c)
    }
    /// One character on, kept in the code.
    fn take(&mut self) -> char {
        let c = self.peek(0);
        self.code.push(c);
        self.line += (c == '\n') as usize;
        self.i += 1;
        c
    }
    fn name(&mut self) -> String {
        let mut s = String::new();
        while named(self.peek(0)) {
            s.push(self.take());
        }
        s
    }
    /// Past white space and comments.
    fn blank(&mut self) {
        loop {
            let end = if self.starts("//") { "\n" } else if self.starts("/*") { "*/" } else { "" };
            if !end.is_empty() {
                let from = self.i + 2;
                while self.i < self.c.len() && !(self.i >= from && self.starts(end)) {
                    let c = self.peek(0);
                    self.code.push(if c == '\n' { '\n' } else { ' ' });
                    self.line += (c == '\n') as usize;
                    self.i += 1;
                }
                if end == "*/" {
                    self.i = (self.i + 2).min(self.c.len());
                }
            } else if self.peek(0).is_whitespace() {
                self.take();
            } else {
                return;
            }
        }
    }
    /// The quoted text that begins here, without its quotes; a template's holes are read as they come.
    fn quoted(&mut self) -> String {
        let quote = self.take();
        let mut s = String::new();
        while self.i < self.c.len() && self.peek(0) != quote {
            if quote == '`' && self.starts("${") {
                self.take();
                self.take();
                self.script(At::Elsewhere);
                s.push_str("${}");
                continue;
            }
            if self.peek(0) == '\\' {
                self.take();
            }
            s.push(self.take());
        }
        if self.i < self.c.len() {
            self.take();
        }
        s
    }
    fn pattern(&mut self) {
        self.take();
        let mut class = false;
        while self.i < self.c.len() && self.peek(0) != '\n' && (class || self.peek(0) != '/') {
            match self.peek(0) {
                '\\' => { self.take(); }
                '[' => class = true,
                ']' => class = false,
                _ => {}
            }
            self.take();
        }
        self.take();
    }

    /// Statements or an expression, up to the bracket that closes what it stands in (which is taken too) or the end.
    fn script(&mut self, at: At) {
        let mut open = vec![Open { at, through: false }];
        let mut last = Last::Nothing;
        let mut compares = false;
        loop {
            self.blank();
            if self.i >= self.c.len() {
                return;
            }
            let c = self.peek(0);
            let compared = std::mem::take(&mut compares);
            match c {
                '\'' | '"' | '`' => {
                    let (line, index) = (self.line, self.texts.len());
                    let text = self.quoted();
                    let at = open.iter().rev().find(|o| !o.through).map_or(At::Elsewhere, |o| o.at.clone());
                    let rest = &self.c[self.i.min(self.c.len())..];
                    let after: String = rest.iter().skip_while(|c| c.is_whitespace()).take(3).collect();
                    let compared = compared || ["==", "!=", "in "].iter().any(|o| after.starts_with(o));
                    self.texts.insert(index, Text { text, line, at, between_tags: false, compared });
                    last = Last::Value;
                }
                '0'..='9' => {
                    while named(self.peek(0)) || self.peek(0) == '.' {
                        self.take();
                    }
                    last = Last::Value;
                }
                c if named(c) => {
                    let mut name = self.name();
                    compares = ["case", "from", "import"].contains(&name.as_str());
                    if KEYWORDS.contains(&name.as_str()) && !self.before_is_dot(name.chars().count()) {
                        last = if name == "import" { Last::Name(name) } else { Last::Nothing };
                        continue;
                    }
                    if let Last::Name(of) = &last
                        && of.ends_with('.')
                    {
                        name.insert_str(0, of);
                    }
                    last = Last::Name(name);
                }
                '.' | '?' if c == '.' || self.starts("?.") => {
                    self.take();
                    if c == '?' {
                        self.take();
                    }
                    last = match last {
                        Last::Name(n) => Last::Name(n + "."),
                        Last::Value => Last::Name(".".into()),
                        Last::Nothing => Last::Nothing,
                    };
                }
                '(' => {
                    self.take();
                    open.push(match &last {
                        Last::Name(n) => Open { at: At::Call(n.clone(), 0), through: false },
                        Last::Value => Open { at: At::Call(String::new(), 0), through: false },
                        Last::Nothing => Open { at: At::Elsewhere, through: true },
                    });
                    last = Last::Nothing;
                }
                '[' | '{' => {
                    self.take();
                    open.push(Open { at: At::Elsewhere, through: false });
                    last = Last::Nothing;
                }
                ')' | ']' | '}' => {
                    self.take();
                    open.pop();
                    if open.is_empty() {
                        return;
                    }
                    last = Last::Value;
                }
                ',' | ';' => {
                    self.take();
                    match open.last_mut().map(|o| &mut o.at) {
                        Some(At::Call(_, n)) => *n += 1,
                        Some(at @ At::Property(_)) => *at = At::Elsewhere,
                        _ => {}
                    }
                    last = Last::Nothing;
                }
                ':' => {
                    self.take();
                    if open.len() > 1
                        && let Some(Open { at: at @ At::Elsewhere, through: false }) = open.last_mut()
                        && let Last::Name(n) = &last
                    {
                        *at = At::Property(n.clone());
                    }
                    last = Last::Nothing;
                }
                '/' if last == Last::Nothing => {
                    self.pattern();
                    last = Last::Value;
                }
                '<' if self.elements && last == Last::Nothing && self.element_here() => {
                    self.element();
                    last = Last::Value;
                }
                // `find<Play>('…')`: the types a call is given stand between its name and what it is called with.
                '<' if matches!(last, Last::Name(_)) && self.types_of_a_call() > 0 => {
                    for _ in 0..self.types_of_a_call() {
                        self.take();
                    }
                }
                '=' | '!' if self.peek(1) == '=' => {
                    while self.peek(0) == '=' || self.peek(0) == '!' {
                        self.take();
                    }
                    compares = true;
                    last = Last::Nothing;
                }
                // `x!` says a value is there: what follows it is still the value's.
                '!' if last != Last::Nothing => {
                    self.take();
                }
                _ => {
                    self.take();
                    last = Last::Nothing;
                }
            }
        }
    }
    fn before_is_dot(&self, length: usize) -> bool {
        self.i > length && self.c[self.i - length - 1] == '.'
    }

    /// Whether the `<` here opens an element rather than a function's type parameters (`<T,>(…)`, `<T extends …>(…)`).
    fn element_here(&self) -> bool {
        let mut n = 1;
        while named(self.peek(n)) || matches!(self.peek(n), '.' | '-') {
            n += 1;
        }
        if n == 1 {
            return self.peek(1) == '>';
        }
        while self.peek(n).is_whitespace() {
            n += 1;
        }
        !(self.peek(n) == ',' || "extends".chars().enumerate().all(|(k, c)| self.peek(n + k) == c))
    }

    /// How long the types between `<` and `>` are, if a call's `(` comes straight after them.
    fn types_of_a_call(&self) -> usize {
        let (mut n, mut depth) = (0, 0);
        loop {
            let c = self.peek(n);
            match c {
                '<' => depth += 1,
                '>' if self.peek(n - 1) != '=' => depth -= 1,
                c if named(c) || c.is_whitespace() || ".,|[]'\"{}:;?>-".contains(c) && c != '\0' => {}
                _ => return 0,
            }
            n += 1;
            if depth == 0 {
                return if self.peek(n) == '(' { n } else { 0 };
            }
        }
    }

    /// An element and everything in it, from its `<`.
    fn element(&mut self) {
        self.take();
        while named(self.peek(0)) || matches!(self.peek(0), '.' | '-' | ':') {
            self.take();
        }
        // `<DataTable<Row> …>`: the type it is given.
        let mut types = 0;
        while self.peek(0) == '<' || types > 0 {
            types += (self.peek(0) == '<') as i32 - (self.peek(0) == '>') as i32;
            self.take();
        }
        loop {
            self.blank();
            match self.peek(0) {
                '\0' => return,
                '>' => {
                    self.take();
                    return self.children();
                }
                '/' => {
                    self.take();
                    self.blank();
                    self.take();
                    return;
                }
                '{' => {
                    self.take();
                    self.script(At::Elsewhere);
                }
                _ => self.attribute(),
            }
        }
    }
    fn attribute(&mut self) {
        let mut name = String::new();
        while named(self.peek(0)) || matches!(self.peek(0), '-' | ':') {
            name.push(self.take());
        }
        if name.is_empty() {
            self.take();
            return;
        }
        self.blank();
        if self.peek(0) != '=' {
            return;
        }
        self.take();
        self.blank();
        match self.peek(0) {
            '{' => {
                self.take();
                self.script(At::Attribute(name));
            }
            '<' => self.element(),
            _ => {
                let line = self.line;
                let quote = self.take();
                let mut text = String::new();
                while self.i < self.c.len() && self.peek(0) != quote {
                    text.push(self.take());
                }
                self.take();
                self.texts.push(Text { text, line, at: At::Attribute(name), between_tags: false, compared: false });
            }
        }
    }
    fn children(&mut self) {
        let (mut text, mut line) = (String::new(), self.line);
        loop {
            let c = self.peek(0);
            if !matches!(c, '{' | '<' | '\0') {
                if text.trim().is_empty() {
                    line = self.line;
                }
                text.push(self.take());
                continue;
            }
            if !text.trim().is_empty() {
                self.texts.push(Text { text: text.trim().to_string(), line, at: At::Child, between_tags: true, compared: false });
            }
            text.clear();
            match c {
                '{' => {
                    self.take();
                    self.script(At::Child);
                }
                '<' if self.peek(1) == '/' => {
                    while self.i < self.c.len() && self.take() != '>' {}
                    return;
                }
                '<' => self.element(),
                _ => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(source: &str) -> Vec<(String, At)> {
        read("a.tsx", source).texts.into_iter().map(|t| (t.text, t.at)).collect()
    }
    fn call(name: &str, argument: usize) -> At {
        At::Call(name.into(), argument)
    }

    #[test]
    fn a_string_is_found_with_the_call_and_the_argument_it_is() {
        assert_eq!(texts("t('a.b', { n: 'c' }); tOr(`d.${x ? 'e' : y}`, 'f')"), [
            ("a.b".into(), call("t", 0)), ("c".into(), At::Property("n".into())),
            ("d.${}".into(), call("tOr", 0)), ("e".into(), At::Elsewhere), ("f".into(), call("tOr", 1)),
        ]);
        assert_eq!(texts("document.querySelector('a b'); t(on ? 'x' : 'y'); list['z']"), [
            ("a b".into(), call("document.querySelector", 0)), ("x".into(), call("t", 0)), ("y".into(), call("t", 0)), ("z".into(), At::Elsewhere),
        ]);
        assert_eq!(texts("all<Map<string, 'a'>>('b'); n < m; f(a < b, 'c')"), [("b".into(), call("all", 0)), ("c".into(), call("f", 1))]);
    }

    #[test]
    fn words_between_tags_and_in_attributes_are_found_however_deep() {
        let source = r#"
            const Page = () => (
              <main className="a" {...rest}>
                <p title="Some words">Some <b>bold</b> words, {count < 3 ? <i>few</i> : 'many'}</p>
                {rows.map((row) => <Row<Play> key={row.id} label={row.on ? 'on' : t('off')} done />)}
                It's 5 / 2 // not a comment
              </main>
            );
            const after = 'it';"#;
        let found = read("a.tsx", source).texts;
        let between: Vec<&str> = found.iter().filter(|t| t.between_tags).map(|t| t.text.as_str()).collect();
        assert_eq!(between, ["Some", "bold", "words,", "few", "It's 5 / 2 // not a comment"]);
        let of = |text: &str| found.iter().find(|t| t.text == text).unwrap_or_else(|| panic!("{text} was not found"));
        assert_eq!(of("Some words").at, At::Attribute("title".into()));
        assert_eq!((of("many").at.clone(), of("many").line), (At::Child, 4));
        assert_eq!(of("on").at, At::Attribute("label".into()));
        assert_eq!(of("off").at, call("t", 0));
        assert_eq!(of("it").at, At::Elsewhere, "and the code after it is code again");
    }

    #[test]
    fn a_comment_a_pattern_a_comparison_and_a_type_are_not_texts() {
        let source = "// it's\n/* <p>No</p> */ const a = b.replace(/['\"/]+/g, '') as Foo<'x'>;\nconst pick = <T,>(of: T[], n: number) => n < of.length && of[n]! / 2 > 1 ? kind === 'left' || 'up' in kind : 'right';\nimport { c } from './d';";
        let found = read("a.tsx", source);
        assert!(!found.code.contains("it's") && !found.code.contains("No"), "{}", found.code);
        assert_eq!(found.code.lines().count(), source.lines().count());
        let said: Vec<&str> = found.texts.iter().filter(|t| !t.compared).map(|t| t.text.as_str()).collect();
        assert_eq!(said, ["", "x", "right"]);
        let plain = read("a.ts", "export const first = <T>(of: T[], or = 'none') => of[0] ?? or;");
        assert_eq!(plain.texts.iter().map(|t| (t.text.as_str(), t.between_tags)).collect::<Vec<_>>(), [("none", false)]);
    }
}
