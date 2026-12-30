//! The lines of a page, put together from the letters it draws. A PDF says where each letter
//! stands and nothing about words or lines.

use super::decode;
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, RenderContent, SoftMask, TransformExt,
    font::{Glyph, GlyphRun},
    hayro_cmap::BfString,
    hayro_syntax::{
        content::{TypedIter, ops::TypedInstruction},
        object::{Dict, Name, Object, String as PdfString},
        page::{Page, Resources},
    },
    interpret_page,
    kurbo::{BezPath, Rect},
};
use std::collections::HashMap;
use unicode_normalization::char::compose;

/// Stands for a letter that the file does not name.
pub(super) const UNKNOWN: char = '\u{fffd}';
const MAX_NESTING: usize = 8;
/// A longer text describes a picture or a whole paragraph instead of naming a few letters.
const MAX_ACTUAL: usize = 8;

#[derive(Clone, Copy, Debug, Default)]
struct Style {
    italic: bool,
    bold: bool,
}

impl Style {
    fn of_name(name: &str) -> Self {
        let name = name.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|it| name.contains(it));
        Self {
            italic: has(&["ital", "obliq", "slanted"]) || name.ends_with("-it"),
            bold: has(&["bold", "black", "heavy"]),
        }
    }
}

/// A letter where the page draws it, with `y` going down.
#[derive(Clone, Copy, Debug)]
pub(super) struct Letter {
    pub(super) letter: char,
    x: f64,
    end: f64,
    y: f64,
    size: f64,
    pub(super) italic: bool,
    pub(super) bold: bool,
    /// Whether it is small and above the line, like the number of a note.
    pub(super) is_raised: bool,
}

impl Letter {
    pub(super) fn start(&self) -> f64 {
        self.x
    }

    /// A space in the style of this letter.
    pub(super) fn space(self) -> Self {
        Self {
            letter: ' ',
            ..self
        }
    }

    pub(super) fn end(&self) -> f64 {
        self.end
    }
}

#[derive(Clone, Debug)]
pub(super) struct Line {
    pub(super) letters: Vec<Letter>,
    pub(super) x: f64,
    pub(super) end: f64,
    pub(super) y: f64,
    pub(super) size: f64,
    /// How many letters at its start are large ones that several lines stand beside.
    pub(super) capital: usize,
}

impl Line {
    pub(super) fn text(&self) -> String {
        self.letters.iter().map(|it| it.letter).collect()
    }
}

/// A page, or half of a sheet that shows two.
#[derive(Debug)]
pub(super) struct Sheet {
    pub(super) page: usize,
    pub(super) lines: Vec<Line>,
}

/// A text the page shows in a font with one byte for each letter.
struct Shown {
    style: Style,
    codes: Vec<u8>,
}

/// Lists those texts in the order they are drawn. The interpreter names the other fonts itself.
fn list_shown<'a>(
    operations: TypedIter<'_>,
    resources: &Resources<'a>,
    depth: usize,
    shown: &mut Vec<Shown>,
) {
    let mut fonts: HashMap<Vec<u8>, Option<Style>> = HashMap::new();
    let mut style: Option<Style> = None;
    let mut saved = Vec::new();
    let mut operations = operations;
    while let Some(operation) = operations.next() {
        let mut show = |codes: Vec<u8>| {
            if let Some(style) = style.filter(|_| !codes.is_empty()) {
                shown.push(Shown { style, codes });
            }
        };
        match operation {
            TypedInstruction::SaveState(_) => saved.push(style),
            TypedInstruction::RestoreState(_) => style = saved.pop().unwrap_or(style),
            TypedInstruction::TextFont(font) => {
                style = *fonts
                    .entry(font.0.as_ref().to_vec())
                    .or_insert_with(|| simple_style(&resources.get_font(font.0)?));
            }
            TypedInstruction::ShowText(text) => show(text.0.as_bytes().to_vec()),
            TypedInstruction::NextLineAndShowText(text) => show(text.0.as_bytes().to_vec()),
            TypedInstruction::ShowTextWithParameters(text) => show(text.2.as_bytes().to_vec()),
            TypedInstruction::ShowTexts(parts) => {
                let mut codes = Vec::new();
                for part in parts.0.iter::<Object<'_>>() {
                    if let Object::String(text) = part {
                        codes.extend_from_slice(text.as_bytes());
                    }
                }
                show(codes);
            }
            TypedInstruction::XObject(object) if depth < MAX_NESTING => {
                let Some(form) = resources.get_x_object(object.0) else {
                    continue;
                };
                let is_form = form
                    .dict()
                    .get::<Name<'_>>("Subtype")
                    .is_some_and(|it| it.as_str() == "Form");
                if let Some(content) = is_form.then(|| form.decoded().ok()).flatten() {
                    let own = form.dict().get::<Dict<'a>>("Resources").map(Resources::new);
                    let own = own.as_ref().unwrap_or(resources);
                    list_shown(TypedIter::new(&content), own, depth + 1, shown);
                }
            }
            _ => {}
        }
    }
}

fn simple_style(font: &Dict<'_>) -> Option<Style> {
    let kind = font.get::<Name<'_>>("Subtype")?;
    if !["Type1", "MMType1"].contains(&kind.as_str()) {
        return None;
    }
    let name = font.get::<Name<'_>>("BaseFont")?;
    let mut style = Style::of_name(name.as_str());
    if let Some(description) = font.get::<Dict<'_>>("FontDescriptor") {
        let flags = description.get::<u32>("Flags").unwrap_or(0);
        style.italic |= flags & (1 << 6) != 0;
        style.bold |=
            flags & (1 << 18) != 0 || description.get::<f32>("FontWeight").unwrap_or(0.0) >= 600.0;
    }
    Some(style)
}

#[derive(Default)]
struct Collector {
    letters: Vec<Letter>,
    /// Text over the picture of a scanned page, which readers search but do not show.
    hidden: Vec<Letter>,
    images: usize,
    /// The open parts of the page that say what they read, with the letters before each.
    spans: Vec<Option<(String, usize)>>,
    shown: Vec<Shown>,
    next_shown: usize,
}

impl Collector {
    fn style(&mut self, run: &GlyphRun<'_, '_>) -> Style {
        let Some(first) = run.glyphs().first() else {
            return Style::default();
        };
        if let Glyph::Outline(glyph) = &**first
            && let Some(font) = glyph.font_data()
        {
            let named = Style::of_name(font.postscript_name.as_deref().unwrap_or_default());
            return Style {
                italic: named.italic || font.is_italic,
                bold: named.bold || font.weight.is_some_and(|it| it >= 600),
            };
        }
        let is_run = |it: &Shown| {
            it.codes.len() == run.glyphs().len()
                && run
                    .glyphs()
                    .iter()
                    .zip(&it.codes)
                    .all(|(glyph, code)| glyph.char_code() == u32::from(*code))
        };
        // A text drawn twice, as a shape and its outline, stays at the same place of the list.
        let from = self.next_shown.saturating_sub(1);
        match self.shown[from..].iter().position(is_run) {
            Some(at) => {
                self.next_shown = from + at + 1;
                self.shown[from + at].style
            }
            None => Style::default(),
        }
    }
}

impl<'a> Device<'a> for Collector {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let style = self.style(run);
        let mut drawn: Vec<Letter> = Vec::with_capacity(run.glyphs().len());
        for glyph in run.glyphs() {
            let place = props.transform * glyph.transform();
            let [along, across, slant, up, x, y] = place.as_coeffs();
            let size = slant.hypot(up) * 1000.0;
            // Text that is turned is a watermark or a caption beside a picture.
            if along <= 0.0 || across.abs() > along * 0.2 || !(1.0..2000.0).contains(&size) {
                continue;
            }
            let advance = match &**glyph {
                Glyph::Outline(glyph) => glyph.advance_width(),
                Glyph::Type3(glyph) => glyph.advance_width(),
            };
            let width = f64::from(advance.unwrap_or(500.0)).max(0.0) / 1000.0 * size;
            if let Some(last) = drawn.last_mut()
                && last.x < x
            {
                last.end = last.end.min(x);
            }
            let text = match glyph.as_unicode() {
                Some(BfString::Char(letter)) => letter.to_string(),
                Some(BfString::String(text)) => text,
                None => UNKNOWN.to_string(),
            };
            let text: Vec<char> = text.chars().flat_map(plain).collect();
            // A mark drawn after its letter takes no room of its own.
            if let [mark] = text[..]
                && let Some(last) = drawn.last_mut().or(self.letters.last_mut())
                && (last.y - y).abs() < size * 0.5
                && (last.x..last.end + size * 0.2).contains(&x)
                && let Some(letter) = with_mark(last.letter, mark)
            {
                last.letter = letter;
                continue;
            }
            for (at, letter) in text.iter().enumerate() {
                let part = width / text.len() as f64;
                drawn.push(Letter {
                    letter: *letter,
                    x: x + part * at as f64,
                    end: x + part * (at + 1) as f64,
                    y,
                    size,
                    italic: style.italic,
                    bold: style.bold,
                    is_raised: false,
                });
            }
        }
        if matches!(mode, DrawMode::Invisible) {
            self.hidden.append(&mut drawn);
        } else {
            self.letters.append(&mut drawn);
        }
    }

    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {
        self.images += 1;
    }

    fn begin_marked_content(&mut self, _: &[u8], properties: Option<&Dict<'_>>) {
        let text = properties
            .and_then(|it| it.get::<PdfString<'_>>("ActualText"))
            .map(|it| decode(it.as_bytes()))
            .filter(|it| (1..=MAX_ACTUAL).contains(&it.chars().count()));
        self.spans.push(text.map(|it| (it, self.letters.len())));
    }

    fn end_marked_content(&mut self) {
        let Some(Some((text, start))) = self.spans.pop() else {
            return;
        };
        // The letters of a font can have other names than what they show together.
        let Some(drawn) = self.letters.get(start..).filter(|it| !it.is_empty()) else {
            return;
        };
        let first = drawn[0];
        let end = drawn.iter().map(|it| it.end).fold(first.end, f64::max);
        if drawn.len() > MAX_ACTUAL || drawn.iter().any(|it| (it.y - first.y).abs() > first.size) {
            return;
        }
        let text: Vec<char> = text.chars().flat_map(plain).collect();
        let part = (end - first.x) / text.len() as f64;
        self.letters.truncate(start);
        self.letters
            .extend(text.iter().enumerate().map(|(at, letter)| Letter {
                letter: *letter,
                x: first.x + part * at as f64,
                end: first.x + part * (at + 1) as f64,
                ..first
            }));
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// The letters that a glyph stands for: a ligature is several.
fn plain(letter: char) -> Vec<char> {
    match letter {
        'ﬀ' => vec!['f', 'f'],
        'ﬁ' => vec!['f', 'i'],
        'ﬂ' => vec!['f', 'l'],
        'ﬃ' => vec!['f', 'f', 'i'],
        'ﬄ' => vec!['f', 'f', 'l'],
        'ﬅ' | 'ﬆ' => vec!['s', 't'],
        '\u{ad}' | '\u{2010}' => vec!['-'],
        '\u{e000}'..='\u{f8ff}' => vec![UNKNOWN],
        it if it.is_whitespace() => vec![' '],
        it if it.is_control() || matches!(it, '\u{200b}'..='\u{200f}' | '\u{feff}') => vec![],
        it => vec![it],
    }
}

/// What a page shows.
pub(super) struct Drawn {
    letters: Vec<Letter>,
    width: f64,
    pub(super) images: usize,
}

pub(super) fn read_page<'a>(page: &Page<'a>, cache: &InterpreterCache<'a>) -> Drawn {
    let mut collector = Collector::default();
    list_shown(
        page.typed_operations(),
        page.resources(),
        0,
        &mut collector.shown,
    );
    let (width, height) = page.render_dimensions();
    let settings = InterpreterSettings {
        render_content: RenderContent::PAGE,
        ..InterpreterSettings::default()
    };
    let mut context = Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0.0, 0.0, width.into(), height.into()),
        cache,
        page.xref(),
        settings,
    );
    interpret_page(page, &mut context, &mut collector);
    let mut letters = collector.letters;
    if letters.iter().all(|it| it.letter == ' ') {
        letters = collector.hidden;
    }
    // What lies outside of the sheet is not printed.
    let (width, height) = (f64::from(width), f64::from(height));
    letters.retain(|it| (0.0..=width).contains(&it.x) && (0.0..=height).contains(&it.y));
    Drawn {
        letters,
        width,
        images: collector.images,
    }
}

/// The empty space down the middle of a sheet, between two pages printed side by side.
fn fold(letters: &[Letter], width: f64) -> Option<(f64, f64)> {
    let mut words: Vec<_> = letters
        .iter()
        .filter(|it| it.letter != ' ')
        .map(|it| (it.x, it.end))
        .collect();
    words.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = 0.0_f64;
    for (x, letter_end) in &words {
        let is_middle = (width * 0.4..width * 0.6).contains(&f64::midpoint(end, *x));
        if x - end > width * 0.03 && is_middle {
            let left = words.iter().filter(|it| it.0 < *x).count();
            return (left.min(words.len() - left) * 4 > words.len()).then_some((end, *x));
        }
        end = end.max(*letter_end);
    }
    None
}

/// Makes sheets of the pages. A book printed with two pages on each sheet is cut at the fold.
pub(super) fn sheets(pages: Vec<Drawn>) -> Vec<Sheet> {
    let mut folds: Vec<_> = pages
        .iter()
        .filter_map(|page| fold(&page.letters, page.width))
        .map(|(left, right)| f64::midpoint(left, right))
        .collect();
    folds.sort_by(f64::total_cmp);
    let written = pages.iter().filter(|it| !it.letters.is_empty()).count();
    let fold = (folds.len() * 2 > written).then(|| folds[folds.len() / 2]);
    let mut sheets = Vec::new();
    for (page, drawn) in pages.into_iter().enumerate() {
        let is_cut = |fold: &f64| {
            !drawn
                .letters
                .iter()
                .any(|it| it.x < *fold && it.end > *fold)
        };
        if let Some(fold) = fold.filter(is_cut) {
            let (left, right) = drawn
                .letters
                .into_iter()
                .partition(|it: &Letter| it.x < fold);
            sheets.extend([left, right].map(|it| Sheet {
                page,
                lines: lines(it),
            }));
        } else {
            sheets.push(Sheet {
                page,
                lines: lines(drawn.letters),
            });
        }
    }
    sheets
}

fn lines(letters: Vec<Letter>) -> Vec<Line> {
    // Letters that follow each other are a run, and the runs at one height are a line.
    let mut runs: Vec<Vec<Letter>> = Vec::new();
    for letter in letters {
        if let Some(run) = runs.last_mut()
            && let Some(last) = run.last()
            && (last.y - letter.y).abs() < last.size * 0.05
            && (last.size / letter.size - 1.0).abs() < 0.1
            && (-0.5..3.0).contains(&((letter.x - last.end) / last.size))
        {
            run.push(letter);
        } else {
            runs.push(vec![letter]);
        }
    }
    runs.retain(|run| run.iter().any(|it| it.letter != ' '));
    let mut sizes: Vec<f64> = runs.iter().flatten().map(|it| it.size).collect();
    sizes.sort_by(f64::total_cmp);
    let usual = sizes.get(sizes.len() / 2).copied().unwrap_or(0.0);
    let (capitals, mut runs): (Vec<_>, Vec<_>) = runs.into_iter().partition(|run| {
        run.len() <= 2
            && run[0].size > usual * 1.8
            && run.iter().any(|it| it.letter.is_alphabetic())
    });
    // The longest run says best where a line stands and how large it is.
    runs.sort_by_key(|run| std::cmp::Reverse(run.len()));
    let mut lines: Vec<Line> = Vec::new();
    for run in runs {
        let (y, size) = (run[0].y, run[0].size);
        let line = lines.iter_mut().find(|line| {
            let distance = (line.y - y).abs();
            distance < line.size.max(size) * if size < line.size * 0.85 { 0.5 } else { 0.25 }
        });
        match line {
            Some(line) => line.letters.extend(run),
            None => lines.push(Line {
                letters: run,
                x: 0.0,
                end: 0.0,
                y,
                size,
                capital: 0,
            }),
        }
    }
    lines.iter_mut().for_each(finish);
    lines.sort_by(|a, b| a.y.total_cmp(&b.y));
    for capital in capitals {
        add_capital(&mut lines, capital);
    }
    lines
}

/// Puts the letters of a line in order, with a space where there is room for one.
fn finish(line: &mut Line) {
    line.letters.sort_by(|a, b| a.x.total_cmp(&b.x));
    // Some programs draw a letter twice to make it bold.
    line.letters.dedup_by(|next, last| {
        next.letter == last.letter && (next.x - last.x).abs() < last.size * 0.1
    });
    join_accents(&mut line.letters);
    let has_spaces = line.letters.iter().any(|it| it.letter == ' ');
    let mut gaps: Vec<f64> = line
        .letters
        .windows(2)
        .map(|pair| (pair[1].x - pair[0].end) / line.size)
        .collect();
    gaps.sort_by(f64::total_cmp);
    // Titles are often written with wide spaces between their letters.
    let usual = gaps.get(gaps.len() / 2).copied().unwrap_or(0.0).max(0.0);
    let space = usual + if has_spaces { 0.3 } else { 0.17 };
    let mut letters: Vec<Letter> = Vec::with_capacity(line.letters.len() + 16);
    for mut letter in std::mem::take(&mut line.letters) {
        letter.is_raised = letter.size < line.size * 0.8 && letter.y < line.y - line.size * 0.15;
        let Some(last) = letters.last().copied() else {
            if letter.letter != ' ' {
                letters.push(letter);
            }
            continue;
        };
        if last.letter == ' ' && letter.letter == ' ' {
            continue;
        }
        let is_wide = letter.x - last.end > line.size * space;
        if is_wide && last.letter != ' ' && letter.letter != ' ' {
            letters.push(Letter {
                letter: ' ',
                x: last.end,
                end: letter.x,
                ..last
            });
        }
        letters.push(letter);
    }
    letters.pop_if(|it| it.letter == ' ');
    line.x = letters.first().map_or(0.0, |it| it.x);
    line.end = letters.iter().map(|it| it.end).fold(0.0, f64::max);
    line.letters = letters;
}

/// The letter with an accent, when the mark is one.
fn with_mark(letter: char, mark: char) -> Option<char> {
    // An i under an accent is often drawn without its dot.
    let base = if letter == 'ı' { 'i' } else { letter };
    ('\u{300}'..='\u{327}')
        .contains(&mark)
        .then(|| compose(base, mark))?
}

/// Some files draw an accent and its letter apart, one over the other.
fn join_accents(letters: &mut Vec<Letter>) {
    let mut at = 0;
    while at < letters.len() {
        let accent = letters[at];
        let mark = match accent.letter {
            '`' => '\u{300}',
            '´' => '\u{301}',
            '^' | 'ˆ' => '\u{302}',
            '˜' => '\u{303}',
            '¨' => '\u{308}',
            '¸' => '\u{327}',
            it if ('\u{300}'..='\u{327}').contains(&it) => it,
            _ => {
                at += 1;
                continue;
            }
        };
        let is_over = |other: &Letter| {
            let shared = accent.end.min(other.end) - accent.x.max(other.x);
            shared > (accent.end - accent.x).min(other.end - other.x) * 0.5
        };
        let is_combining = mark == accent.letter;
        let joined = [at.checked_sub(1), Some(at + 1)]
            .into_iter()
            .flatten()
            .filter_map(|other| Some((other, *letters.get(other)?)))
            .filter(|(place, other)| is_over(other) || is_combining && *place < at)
            .find_map(|(place, other)| Some((place, with_mark(other.letter, mark)?)));
        if let Some((place, letter)) = joined {
            letters[place].letter = letter;
            letters.remove(at);
        } else {
            at += 1;
        }
    }
}

/// Puts the large first letter of a chapter at the start of the first line beside it.
fn add_capital(lines: &mut Vec<Line>, capital: Vec<Letter>) {
    let (first, last) = (capital[0], capital[capital.len() - 1]);
    let beside = |line: &Line| {
        line.y > first.y - first.size * 0.9
            && line.y <= first.y + line.size * 0.4
            && line.x > first.x
            && line.x < last.end + first.size
    };
    let mut is_first = true;
    for line in lines.iter_mut().filter(|line| beside(line)) {
        line.x = first.x;
        if std::mem::take(&mut is_first) {
            let own = line.letters[0];
            let capital = capital.iter().map(|it| Letter {
                size: own.size,
                y: own.y,
                ..*it
            });
            line.capital = capital.len();
            line.letters.splice(0..0, capital);
        }
    }
    if is_first {
        let mut line = Line {
            letters: capital,
            x: 0.0,
            end: 0.0,
            y: first.y,
            size: first.size,
            capital: 0,
        };
        finish(&mut line);
        let at = lines.partition_point(|it| it.y <= line.y);
        lines.insert(at, line);
    }
}
