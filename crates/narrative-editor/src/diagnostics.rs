//! Local diagnostics and revision-bound quick fixes. Providers only receive bounded prose input.
mod rules;

use crate::{ChapterBinding, Editor, Error, Result};
use narrative_core::{ByteRange, ContentHash};
use narrative_project::{Project, RangeBuffer, authoring::FormatVersion};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};
use uuid::Uuid;

const MAX_SOURCE: usize = 2 * 1024 * 1024;
const MAX_PARAGRAPH: usize = 32 * 1024;
const MAX_PARAGRAPHS_CACHED: usize = 4096;
const MAX_OBSERVATIONS: usize = 32;
const MAX_FINDINGS: usize = 2000;
const STALE: &str = "The passage changed. Wait for the current diagnostics and try again.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tier {
    Deterministic,
    Linguistic,
    Semantic,
}

#[derive(Clone, Copy, Debug, Serialize, Eq, PartialEq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Suggestion,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Repetition,
    Whitespace,
    Typography,
    Lexical,
    Readability,
    Spelling,
    Grammar,
    Continuity,
    Terminology,
    Translation,
}

/// Local providers are deterministic for the supplied paragraph and configuration.
/// Semantic or linguistic providers can implement the contract without being scheduled by typing.
pub trait Provider: Send + Sync {
    fn source(&self) -> &'static str;
    fn tier(&self) -> Tier;
    fn analyze(&self, input: &ParagraphInput<'_>, output: &mut Vec<Observation>);
}

pub struct ParagraphInput<'a> {
    pub text: &'a str,
    pub prose: &'a [(usize, usize)],
    pub locale: &'a str,
    pub patterns: &'a [String],
    pub vocabulary: &'a [String],
}

/// A candidate with paragraph-relative UTF-8 bytes and an optional literal replacement.
pub struct Observation {
    pub rule: String,
    pub category: Category,
    pub severity: Severity,
    pub range: ByteRange,
    pub message: String,
    pub explanation: Option<String>,
    pub replacement: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct RulePreferences {
    disabled: Vec<String>,
    patterns: Vec<String>,
    vocabulary: Vec<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Preferences {
    schema_version: FormatVersion<1>,
    rules: RulePreferences,
    intentional: HashSet<ContentHash>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub enum AnalysisSource {
    Draft {
        buffer: RangeBuffer,
    },
    Saved {
        document_id: Uuid,
        scene_id: Option<Uuid>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum DiagnosticsRequest {
    Analyze {
        input: AnalysisSource,
    },
    Keep {
        buffer: RangeBuffer,
        finding: ContentHash,
        source_hash: ContentHash,
    },
    Preview {
        buffer: RangeBuffer,
        finding: ContentHash,
        source_hash: ContentHash,
    },
    Undo {
        binding: ChapterBinding,
    },
    Preferences {
        document_id: Option<Uuid>,
    },
    SpellingVocabulary,
    AddSpellingWord {
        word: String,
    },
    SavePreferences {
        document_id: Option<Uuid>,
        expected: RulePreferences,
        rules: RulePreferences,
    },
}

#[derive(Serialize)]
pub struct Diagnostic {
    id: ContentHash,
    source: &'static str,
    rule: String,
    severity: Severity,
    category: Category,
    range: ByteRange,
    utf16: ByteRange,
    scene_number: usize,
    message: String,
    explanation: Option<String>,
    original: String,
    replacement: Option<String>,
    can_keep: bool,
}

#[derive(Serialize)]
struct Report {
    binding: narrative_project::RevisionBinding,
    scene_id: Option<Uuid>,
    source_hash: ContentHash,
    findings: Vec<Diagnostic>,
    analyzed_paragraphs: usize,
    reused_paragraphs: usize,
    complete: bool,
}

struct ParagraphResult {
    observations: Vec<(&'static str, Observation)>,
    complete: bool,
}

pub struct Engine {
    providers: Vec<Box<dyn Provider>>,
    paragraphs: HashMap<ContentHash, Arc<ParagraphResult>>,
    order: VecDeque<ContentHash>,
}

impl Default for Engine {
    fn default() -> Self {
        Self {
            providers: vec![Box::new(rules::ProseRules)],
            paragraphs: HashMap::new(),
            order: VecDeque::new(),
        }
    }
}

impl Engine {
    pub fn register(&mut self, provider: Box<dyn Provider>) -> bool {
        if self
            .providers
            .iter()
            .any(|entry| entry.source() == provider.source())
        {
            return false;
        }
        self.providers.push(provider);
        self.paragraphs.clear();
        self.order.clear();
        true
    }

    fn paragraph(
        &mut self,
        key: ContentHash,
        input: &ParagraphInput<'_>,
    ) -> (Arc<ParagraphResult>, bool) {
        if let Some(result) = self.paragraphs.get(&key) {
            return (result.clone(), true);
        }
        let mut results = Vec::new();
        for provider in self
            .providers
            .iter()
            .filter(|provider| provider.tier() == Tier::Deterministic)
        {
            let mut candidates = Vec::new();
            provider.analyze(input, &mut candidates);
            results.extend(
                candidates
                    .into_iter()
                    .filter(|candidate| {
                        candidate.range.start < candidate.range.end
                            && input.prose.iter().any(|&(from, to)| {
                                from <= candidate.range.start && candidate.range.end <= to
                            })
                            && candidate.range.slice(input.text).is_some()
                    })
                    .map(|candidate| (provider.source(), candidate)),
            );
        }
        results.sort_by_key(|(_, entry)| (entry.range.start, entry.range.end));
        let complete = results.len() <= MAX_OBSERVATIONS;
        results.truncate(MAX_OBSERVATIONS);
        let result = Arc::new(ParagraphResult {
            observations: results,
            complete,
        });
        if self.order.len() >= MAX_PARAGRAPHS_CACHED
            && let Some(oldest) = self.order.pop_front()
        {
            self.paragraphs.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.paragraphs.insert(key, result.clone());
        (result, false)
    }

    fn analyze(&mut self, buffer: &RangeBuffer, context: ScanContext<'_>) -> Result<Report> {
        let source = &buffer.text;
        let mut report = Report {
            binding: buffer.saved.clone(),
            scene_id: buffer.scene_id,
            source_hash: ContentHash::of(source.as_bytes()),
            findings: vec![],
            analyzed_paragraphs: 0,
            reused_paragraphs: 0,
            complete: source.len() <= MAX_SOURCE,
        };
        if !report.complete {
            return Ok(report);
        }
        let config = ContentHash::of(&serde_json::to_vec(&(context.locale, context.rules))?);
        let paragraphs = paragraphs(source, context.separator);
        let mut counts = HashMap::new();
        let samples: Vec<_> = paragraphs
            .iter()
            .map(|paragraph| {
                let text = &source[paragraph.from..paragraph.to];
                let hash = ContentHash::of(text.as_bytes());
                let scene = context.scene_at(paragraph);
                *counts.entry((scene.0, hash.clone())).or_insert(0usize) += 1;
                (paragraph, text, hash, scene)
            })
            .collect();
        let mut ids = HashSet::new();
        for (paragraph, text, hash, (scene, number)) in samples {
            if text.len() > MAX_PARAGRAPH || report.findings.len() >= MAX_FINDINGS {
                report.complete = false;
                continue;
            }
            let key = ContentHash::of(&serde_json::to_vec(&(&config, &hash, &paragraph.prose))?);
            let input = ParagraphInput {
                text,
                prose: &paragraph.prose,
                locale: context.locale,
                patterns: &context.rules.patterns,
                vocabulary: &context.rules.vocabulary,
            };
            let (entries, cached) = self.paragraph(key, &input);
            report.complete &= entries.complete;
            if cached {
                report.reused_paragraphs += 1;
            } else {
                report.analyzed_paragraphs += 1;
            }
            let unique = scene.is_some() && counts[&(scene, hash.clone())] == 1;
            for (provider, entry) in &entries.observations {
                if context.rules.disabled.contains(&entry.rule) {
                    continue;
                }
                let signature = ContentHash::of(&serde_json::to_vec(&(
                    provider,
                    &entry.rule,
                    scene,
                    &hash,
                    entry.range,
                ))?);
                if unique && context.intentional.contains(&signature) {
                    continue;
                }
                let range =
                    (paragraph.from + entry.range.start..paragraph.from + entry.range.end).into();
                let id = if unique {
                    signature
                } else {
                    ContentHash::of(&serde_json::to_vec(&(
                        signature,
                        &report.source_hash,
                        range,
                    ))?)
                };
                if !ids.insert(id.clone()) {
                    continue;
                }
                let Some(original) = entry.range.slice(text) else {
                    continue;
                };
                report.findings.push(Diagnostic {
                    id,
                    source: provider,
                    rule: entry.rule.clone(),
                    severity: entry.severity,
                    category: entry.category,
                    range,
                    utf16: ByteRange::from(0..0),
                    scene_number: number,
                    message: entry.message.clone(),
                    explanation: entry.explanation.clone(),
                    original: original.into(),
                    replacement: entry.replacement.clone(),
                    can_keep: unique,
                });
            }
        }
        if report.findings.len() > MAX_FINDINGS {
            report.findings.truncate(MAX_FINDINGS);
            report.complete = false;
        }
        let mut offsets: Vec<_> = report
            .findings
            .iter()
            .flat_map(|item| [item.range.start, item.range.end])
            .collect();
        offsets.sort_unstable();
        offsets.dedup();
        let mut points = HashMap::with_capacity(offsets.len());
        let mut position = 0;
        let mut utf16 = 0;
        for offset in offsets {
            let segment = &source[position..offset];
            utf16 += if position == 0 {
                editor_offset(segment)
            } else {
                editor_offset_segment(segment)
            };
            points.insert(offset, utf16);
            position = offset;
        }
        for item in &mut report.findings {
            item.utf16 = (points[&item.range.start]..points[&item.range.end]).into();
        }
        Ok(report)
    }
}

struct Paragraph {
    from: usize,
    to: usize,
    scene: usize,
    prose: Vec<(usize, usize)>,
}

fn paragraphs(source: &str, separator: &str) -> Vec<Paragraph> {
    let markdown = source.strip_prefix('\u{feff}').unwrap_or(source);
    let offset = source.len() - markdown.len();
    let mut scene = 0;
    let mut depth = 0usize;
    let mut paragraph = None::<Paragraph>;
    let mut out = Vec::new();
    for (event, range) in Parser::new(markdown).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 && matches!(tag, Tag::Paragraph) {
                    paragraph = Some(Paragraph {
                        from: range.start + offset,
                        to: range.end + offset,
                        scene,
                        prose: vec![],
                    });
                }
                depth += 1;
            }
            Event::End(tag) => {
                depth -= 1;
                if depth == 0
                    && tag == TagEnd::Paragraph
                    && let Some(complete) = paragraph.take()
                {
                    out.push(complete);
                }
            }
            Event::Text(_) if depth == 1 => {
                if let Some(paragraph) = paragraph.as_mut() {
                    let start = range.start + offset - paragraph.from;
                    let end = range.end + offset - paragraph.from;
                    if let Some(previous) = paragraph.prose.last_mut()
                        && previous.1 == start
                    {
                        previous.1 = end;
                    } else {
                        paragraph.prose.push((start, end));
                    }
                }
            }
            Event::Rule if depth == 0 && markdown[range].trim() == separator => scene += 1,
            _ => {}
        }
    }
    out
}

/// Markdown text ranges in source byte coordinates, excluding code, markup and link destinations.
pub fn spelling_prose(source: &str) -> Vec<std::ops::Range<usize>> {
    let mut in_code = false;
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for (event, range) in Parser::new_ext(source, Options::ENABLE_FOOTNOTES).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_)) => in_code = true,
            Event::End(TagEnd::CodeBlock) => in_code = false,
            Event::Text(text) if !in_code && source.get(range.clone()) == Some(text.as_ref()) => {
                if let Some(previous) = ranges.last_mut()
                    && previous.end == range.start
                {
                    previous.end = range.end;
                } else {
                    ranges.push(range);
                }
            }
            _ => {}
        }
    }
    ranges
}

struct ScanContext<'a> {
    locale: &'a str,
    separator: &'a str,
    rules: &'a RulePreferences,
    intentional: &'a HashSet<ContentHash>,
    scenes: &'a [(Uuid, ByteRange)],
    active_scene: Option<(Uuid, usize)>,
    exact_layout: bool,
}

impl ScanContext<'_> {
    fn scene_at(&self, paragraph: &Paragraph) -> (Option<Uuid>, usize) {
        if let Some((id, index)) = self.active_scene {
            return (Some(id), index);
        }
        if self.exact_layout
            && let Some((index, (id, _))) =
                self.scenes.iter().enumerate().find(|(_, (_, range))| {
                    range.start <= paragraph.from && paragraph.to <= range.end
                })
        {
            return (Some(*id), index);
        }
        // A dirty chapter may split or reorder scenes. Only expose provisional grouping.
        (None, paragraph.scene)
    }
}

impl Editor {
    /// Register a provider for this open project. Typing schedules only deterministic providers.
    pub fn register_diagnostic_provider(&self, provider: Box<dyn Provider>) -> Result<bool> {
        Ok(self
            .diagnostic_engine
            .lock()
            .map_err(|_| Error::InvalidTask("Diagnostics are unavailable."))?
            .register(provider))
    }

    pub fn diagnostics(&self, command: DiagnosticsRequest) -> Result<Value> {
        Ok(match command {
            DiagnosticsRequest::Analyze { input } => {
                let buffer = match input {
                    AnalysisSource::Draft { buffer } => buffer,
                    AnalysisSource::Saved {
                        document_id,
                        scene_id,
                    } => {
                        let chapter = self.chapter(document_id)?;
                        let text = match scene_id {
                            Some(id) => chapter
                                .scenes
                                .iter()
                                .find(|scene| scene.id == id)
                                .and_then(|scene| scene.byte_range.slice(&chapter.text))
                                .ok_or(Error::ChangedScene)?
                                .to_owned(),
                            None => chapter.text,
                        };
                        RangeBuffer {
                            saved: chapter.binding.revision(),
                            scene_id,
                            text,
                        }
                    }
                };
                serde_json::to_value(self.analyze_diagnostics(&buffer)?)?
            }
            DiagnosticsRequest::Keep {
                buffer,
                finding,
                source_hash,
            } => {
                let diagnostic = self.current_diagnostic(&buffer, &finding, &source_hash)?;
                if !diagnostic.can_keep {
                    return Err(Error::InvalidTask(
                        "Save the passage and check that it is unique before keeping it as written.",
                    ));
                }
                self.update_diagnostic_preferences(
                    buffer.saved.document_id,
                    |preferences| {
                        preferences.intentional.insert(finding);
                        Ok(())
                    },
                    || self.require_saved_diagnostic(&buffer, &source_hash),
                )?;
                serde_json::to_value(self.analyze_diagnostics(&buffer)?)?
            }
            DiagnosticsRequest::Preview {
                buffer,
                finding,
                source_hash,
            } => {
                let diagnostic = self.current_diagnostic(&buffer, &finding, &source_hash)?;
                let replacement = diagnostic.replacement.ok_or(Error::InvalidTask(
                    "This diagnostic has no automatic correction.",
                ))?;
                let range = ByteRange {
                    start: editor_offset(&buffer.text[..diagnostic.range.start]),
                    end: editor_offset(&buffer.text[..diagnostic.range.end]),
                };
                let pin = self.pin_range(&buffer, range)?;
                if pin.selected_text != diagnostic.original {
                    return Err(Error::InvalidTask(STALE));
                }
                let narrative_project::authoring::EditTarget::Ranges { ranges, .. } =
                    pin.scope.target
                else {
                    return Err(Error::InvalidTask(STALE));
                };
                serde_json::to_value(self.propose_range(
                    &pin.scope_sha256,
                    ranges[0].id,
                    replacement,
                )?)?
            }
            DiagnosticsRequest::Undo { binding } => {
                self.project()
                    .reopen()?
                    .undo_chapter_bound(&binding.revision())?;
                serde_json::to_value(self.chapter(binding.document_id)?)?
            }
            DiagnosticsRequest::Preferences { document_id } => json!(
                read_preferences(&self.project(), document_id.unwrap_or(Uuid::nil()))?
                    .0
                    .rules
            ),
            DiagnosticsRequest::SpellingVocabulary => {
                let words = read_preferences(&self.project(), Uuid::nil())?
                    .0
                    .rules
                    .vocabulary;
                let entities = self.project().reopen()?.catalog_entities(None)?;
                let names: Vec<_> = entities
                    .iter()
                    .map(|entity| &entity.metadata.name)
                    .collect();
                let aliases: Vec<_> = entities
                    .iter()
                    .flat_map(|entity| &entity.metadata.aliases)
                    .collect();
                json!({ "words": words, "names": names, "aliases": aliases })
            }
            DiagnosticsRequest::AddSpellingWord { word } => {
                if word.len() > 100
                    || !word.chars().any(char::is_alphabetic)
                    || word
                        .chars()
                        .any(|character| character.is_whitespace() || character.is_control())
                {
                    return Err(Error::InvalidTask(
                        "Expected one spelling word of up to 100 bytes.",
                    ));
                }
                self.update_diagnostic_preferences(
                    Uuid::nil(),
                    |preferences| {
                        let words = &mut preferences.rules.vocabulary;
                        if !words
                            .iter()
                            .any(|entry| entry.to_lowercase() == word.to_lowercase())
                        {
                            if words.len() >= 256 {
                                return Err(Error::InvalidTask(
                                    "The manuscript vocabulary is full.",
                                ));
                            }
                            words.push(word);
                        }
                        Ok(())
                    },
                    || Ok(()),
                )?;
                Value::Null
            }
            DiagnosticsRequest::SavePreferences {
                document_id,
                expected,
                rules,
            } => {
                if [&rules.disabled, &rules.patterns, &rules.vocabulary]
                    .iter()
                    .any(|entries| {
                        entries.len() > 256
                            || entries
                                .iter()
                                .any(|value| value.is_empty() || value.len() > 100)
                    })
                {
                    return Err(Error::InvalidTask(
                        "Diagnostic preferences allow up to 256 entries of 100 bytes each.",
                    ));
                }
                self.update_diagnostic_preferences(
                    document_id.unwrap_or(Uuid::nil()),
                    |preferences| {
                        if preferences.rules != expected {
                            return Err(Error::InvalidTask(
                                "Diagnostic preferences changed. Reopen them to continue.",
                            ));
                        }
                        preferences.rules = rules;
                        Ok(())
                    },
                    || Ok(()),
                )?;
                Value::Null
            }
        })
    }

    fn analyze_diagnostics(&self, buffer: &RangeBuffer) -> Result<Report> {
        let project = self.project().reopen()?;
        let manifest = project.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == buffer.saved.document_id)
            .ok_or(narrative_project::Error::UnknownDocument(
                buffer.saved.document_id,
            ))?;
        let revision = crate::latest(chapter)?;
        if buffer.saved != narrative_project::RevisionBinding::new(chapter.document_id, revision) {
            return Err(Error::ChangedChapter);
        }
        let scenes: Vec<_> = crate::visible_scenes(revision)
            .iter()
            .map(|scene| (scene.id, scene.byte_range))
            .collect();
        let active_scene = buffer
            .scene_id
            .map(|id| {
                scenes
                    .iter()
                    .position(|(scene, _)| id == *scene)
                    .map(|index| (id, index))
                    .ok_or(Error::ChangedScene)
            })
            .transpose()?;
        let (preferences, _) = read_preferences(&project, buffer.saved.document_id)?;
        let mut rules = read_preferences(&project, Uuid::nil())?.0.rules;
        rules.disabled.extend(preferences.rules.disabled);
        rules.patterns.extend(preferences.rules.patterns);
        rules.vocabulary.extend(preferences.rules.vocabulary);
        let context = ScanContext {
            locale: project.config().source_locale.as_str(),
            separator: &revision.scene_separator,
            rules: &rules,
            intentional: &preferences.intentional,
            scenes: &scenes,
            active_scene,
            exact_layout: revision.scene_layout_resolved()
                && ContentHash::of(buffer.text.as_bytes()) == buffer.saved.sha256,
        };
        self.diagnostic_engine
            .lock()
            .map_err(|_| Error::InvalidTask("Diagnostics are unavailable."))?
            .analyze(buffer, context)
    }

    fn current_diagnostic(
        &self,
        buffer: &RangeBuffer,
        finding: &ContentHash,
        hash: &ContentHash,
    ) -> Result<Diagnostic> {
        let report = self.analyze_diagnostics(buffer)?;
        if report.source_hash != *hash {
            return Err(Error::InvalidTask(STALE));
        }
        report
            .findings
            .into_iter()
            .find(|item| item.id == *finding)
            .ok_or(Error::InvalidTask(STALE))
    }

    fn update_diagnostic_preferences(
        &self,
        id: Uuid,
        edit: impl FnOnce(&mut Preferences) -> Result<()>,
        verify: impl FnOnce() -> narrative_project::Result<()>,
    ) -> Result<()> {
        let project = self.project();
        let storage = project.diagnostic_storage();
        let (mut prefs, before) = read_preferences(&self.project(), id)?;
        edit(&mut prefs)?;
        let bytes = serde_json::to_vec(&prefs)?;
        let saved = match before {
            Some(hash) => storage.replace_checked(id, &hash, &bytes, verify)?,
            None => storage.create_checked(id, &bytes, verify)?,
        };
        if !saved {
            return Err(Error::InvalidTask(
                "Diagnostic preferences changed. Try again.",
            ));
        }
        Ok(())
    }

    fn require_saved_diagnostic(
        &self,
        buffer: &RangeBuffer,
        hash: &ContentHash,
    ) -> narrative_project::Result<()> {
        let chapter = self.project().chapter_by_id(buffer.saved.document_id)?;
        let revision = chapter.revision();
        if buffer.saved
            != narrative_project::RevisionBinding::new(buffer.saved.document_id, revision)
        {
            return Err(narrative_project::Error::StaleRevision {
                requested: buffer.saved.revision_id,
                current: revision.id,
            });
        }
        let expected = match buffer.scene_id {
            Some(id) => {
                &revision
                    .scenes
                    .iter()
                    .find(|scene| scene.id == id)
                    .ok_or(narrative_project::Error::UnknownScene(id))?
                    .sha256
            }
            None => &revision.sha256,
        };
        if expected != hash {
            return Err(narrative_project::Error::InvalidRanges(revision.id));
        }
        Ok(())
    }
}

fn editor_offset(prefix: &str) -> usize {
    editor_offset_segment(prefix.strip_prefix('\u{feff}').unwrap_or(prefix))
}

fn editor_offset_segment(prefix: &str) -> usize {
    let mut chars = prefix.chars().peekable();
    let mut size = 0;
    while let Some(ch) = chars.next() {
        if ch == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
        }
        size += ch.len_utf16();
    }
    size
}

fn read_preferences(project: &Project, id: Uuid) -> Result<(Preferences, Option<ContentHash>)> {
    match project.diagnostic_storage().read(id) {
        Ok(bytes) => Ok((
            serde_json::from_slice(&bytes)?,
            Some(ContentHash::of(&bytes)),
        )),
        Err(narrative_project::Error::UnknownWorkflow(_)) => Ok((Preferences::default(), None)),
        Err(error) => Err(error.into()),
    }
}
