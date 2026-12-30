//! Writes the text of a book as Markdown that reads as the same text.

/// Stands for a line break while a paragraph is put together.
pub(super) const BREAK: char = '\u{2028}';

/// Private characters around the number of a note, so that its marks are told from brackets in the
/// text.
pub(super) const CALL: (char, char) = ('\u{e000}', '\u{e001}');

#[derive(Clone, Copy)]
pub(super) struct Letter {
    pub(super) letter: char,
    pub(super) italic: bool,
    pub(super) bold: bool,
}

/// A paragraph of ornaments, such as `* * *`, separates two scenes.
pub(super) fn is_scene_break(text: &str) -> bool {
    let marks: Vec<_> = text.chars().filter(|it| !it.is_whitespace()).collect();
    marks.len() <= 15
        && (marks
            .iter()
            .all(|it| "*⁂✻✽✦★☆❋❖•·~#◊♦◆❦❧☙§_=†".contains(*it))
            || marks.len() >= 3 && marks.iter().all(|it| "-–—―".contains(*it)))
}

/// Writes letters as Markdown that reads as the same text.
pub(super) fn markdown(letters: &[Letter]) -> String {
    let format = |at: usize| (letters[at].italic, letters[at].bold);
    // Marks must touch a word, so a space takes them only between two words that have them.
    let formats: Vec<_> = (0..letters.len())
        .map(|at| {
            if !letters[at].letter.is_whitespace() {
                return format(at);
            }
            let is_word = |other: &usize| !letters[*other].letter.is_whitespace();
            let before = (0..at).rev().find(is_word).map(format);
            let after = (at..letters.len()).find(is_word).map(format);
            before.filter(|_| before == after).unwrap_or_default()
        })
        .collect();
    let marks = |(italic, bold)| match (italic, bold) {
        (true, true) => "***",
        (true, false) => "*",
        (false, true) => "**",
        _ => "",
    };
    let mut text = String::new();
    let mut open = (false, false);
    let mut line = 0;
    for (at, it) in letters.iter().enumerate() {
        if formats[at] != open {
            text.push_str(marks(open));
            open = formats[at];
            text.push_str(marks(open));
        }
        if it.letter == BREAK {
            escape_start(&mut text, line);
            text.push_str("  \n");
            line = text.len();
            continue;
        }
        let near = |at: Option<usize>| at.and_then(|at| letters.get(at)).map(|it| it.letter);
        escape(
            &mut text,
            it.letter,
            near(at.checked_sub(1)),
            near(Some(at + 1)),
        );
    }
    text.push_str(marks(open));
    escape_start(&mut text, line);
    text.replace(CALL.0, "[^").replace(CALL.1, "]")
}

/// Writes one letter so that Markdown does not read it as a mark.
fn escape(text: &mut String, letter: char, before: Option<char>, after: Option<char>) {
    let is_word = |it: Option<char>| it.is_some_and(char::is_alphanumeric);
    let is_mark = match letter {
        '\\' | '*' | '`' => true,
        '_' => !(is_word(before) && is_word(after)),
        '<' => after.is_some_and(|it| it.is_ascii_alphabetic() || "/!?".contains(it)),
        '&' => after.is_some_and(|it| it.is_ascii_alphanumeric() || it == '#'),
        '~' => after == Some('~') || before == Some('~'),
        '[' => after == Some('^'),
        _ => false,
    };
    if is_mark {
        text.push('\\');
    }
    text.push(letter);
}

/// Keeps a line that starts like a heading, a quote or a list from becoming one.
fn escape_start(text: &mut String, line: usize) {
    let start = &text[line..];
    let digits = start.chars().take_while(char::is_ascii_digit).count();
    let is_item = |rest: &str| rest.is_empty() || rest.starts_with([' ', '\n']);
    let at = if start.starts_with(['#', '>']) || start.strip_prefix(['-', '+']).is_some_and(is_item)
    {
        Some(0)
    } else if (1..=9).contains(&digits)
        && start[digits..]
            .strip_prefix(['.', ')'])
            .is_some_and(is_item)
    {
        Some(digits)
    } else {
        None
    };
    if let Some(at) = at {
        text.insert(line + at, '\\');
    }
}

/// Writes the text of a heading as Markdown.
pub(super) fn plain_markdown(text: &str) -> String {
    let letters: Vec<_> = text.chars().collect();
    let mut line = String::new();
    for (at, letter) in letters.iter().enumerate() {
        let before = at.checked_sub(1).map(|at| letters[at]);
        escape(&mut line, *letter, before, letters.get(at + 1).copied());
    }
    line
}
