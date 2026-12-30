use crate::{UiResult, localization::Labels, message};
use krilla::{
    Document,
    color::rgb,
    geom::Point,
    metadata::Metadata,
    page::PageSettings,
    paint::Fill,
    text::{Font, GlyphId, KrillaGlyph},
};
use narrative_editor::TrialConfiguration;
use narrative_workflows::{
    editorial_review::Assessment,
    model_trial::{Connection, Verdict},
};
use parley::{
    FontContext, LayoutContext,
    layout::Alignment,
    style::{FontFamily, FontWeight, LineHeight, StyleProperty},
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, ops::Range};

const WIDTH: f32 = 595.28;
const HEIGHT: f32 = 841.89;
const MARGIN: f32 = 48.0;

#[derive(Deserialize)]
pub(crate) struct Report {
    name: String,
    title: Option<String>,
    task: String,
    instruction: Option<String>,
    source: Option<String>,
    variants: Vec<Variant>,
    revealed: bool,
    settings_visible: bool,
    verdict: Option<Verdict>,
}

#[derive(Deserialize)]
struct Variant {
    finished: bool,
    label: String,
    configuration: Option<TrialConfiguration>,
    actual_model: Option<String>,
    latency_ms: Option<u64>,
    usage: Option<Usage>,
    assessment: Option<Assessment>,
    text: Option<String>,
}

#[derive(Deserialize)]
struct Usage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cached_input_tokens: Option<u64>,
    reasoning_output_tokens: Option<u64>,
    total_tokens: Option<u64>,
}

#[derive(Default)]
struct LayoutText {
    text: String,
    styles: Vec<(Range<usize>, ReportStyle)>,
    section_headers: Vec<Range<usize>>,
}

#[derive(Clone, Copy)]
enum ReportStyle {
    Heading(f32),
    Metadata,
    Prose,
}

impl LayoutText {
    fn line(&mut self, text: &str) {
        self.text.push_str(text.trim_end_matches(['\r', '\n']));
        self.text.push('\n');
    }

    fn write(&mut self, text: &str) {
        self.line(text);
        self.text.push('\n');
    }

    fn heading(&mut self, text: &str, size: f32) {
        let start = self.text.len();
        self.styled_line(text, ReportStyle::Heading(size));
        self.section_headers.push(start..self.text.len());
    }

    fn styled_line(&mut self, text: &str, style: ReportStyle) {
        let start = self.text.len();
        self.line(text);
        self.styles.push((start..self.text.len(), style));
    }
}

fn enum_label(labels: &Labels, prefix: &str, value: impl Serialize) -> String {
    let value = serde_json::to_value(value).expect("serializable comparison category");
    labels
        .get(&format!("{prefix}-{}", value.as_str().unwrap_or_default()))
        .into()
}

impl Report {
    pub(crate) fn ready(&self) -> bool {
        self.variants.iter().any(|variant| variant.finished)
    }

    fn title<'a>(&'a self, labels: &'a Labels) -> &'a str {
        if self.name.is_empty() {
            self.title
                .as_deref()
                .map(|title| title.strip_suffix(".md").unwrap_or(title))
                .unwrap_or_else(|| labels.get("model-trial-title"))
        } else {
            &self.name
        }
    }

    fn content(&self, labels: &Labels) -> LayoutText {
        let mut document = LayoutText::default();
        document.heading(self.title(labels), 24.0);
        document.styled_line(
            labels.get(&format!("model-trial-task-{}", self.task)),
            ReportStyle::Metadata,
        );
        document.line("");
        if let Some(instruction) = self
            .instruction
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            document.heading(labels.get("editorial-disclosure-author_instruction"), 14.0);
            document.write(instruction);
        }
        if self.variants.iter().any(|variant| !variant.finished) {
            document.write(labels.get("comparison-pdf-partial"));
        }
        let source_key = match self.task.as_str() {
            "continue" => "model-trial-scene-end",
            "insert" => "rewrite-insertion-point",
            _ => "comparison-pdf-original",
        };
        document.heading(labels.get(source_key), 14.0);
        document.styled_line(
            self.source
                .as_deref()
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| labels.get("comparison-pdf-source-unavailable")),
            ReportStyle::Prose,
        );
        document.line("");
        for variant in self.variants.iter().filter(|variant| variant.finished) {
            let chosen = self.settings_visible
                && self.revealed
                && self.verdict.as_ref().is_some_and(|verdict| {
                    self.variants
                        .get(verdict.chosen)
                        .is_some_and(|winner| winner.label == variant.label)
                });
            let mut heading = format!("{} {}", labels.get("model-trial-report"), variant.label);
            if chosen {
                heading.push_str(" · ");
                heading.push_str(labels.get("model-trial-chosen"));
            }
            document.heading(&heading, 17.0);
            if let Some(settings) = variant
                .configuration
                .as_ref()
                .filter(|_| self.settings_visible)
            {
                let effort = settings.effort.as_ref().map_or_else(
                    || labels.get("chatgpt-effort-default").to_owned(),
                    |effort| labels.get(&format!("chatgpt-effort-{effort}")).to_owned(),
                );
                let model = variant
                    .actual_model
                    .as_deref()
                    .filter(|model| *model != settings.model)
                    .map_or_else(
                        || settings.model.clone(),
                        |actual| format!("{} → {actual}", settings.model),
                    );
                let connection = settings.connection.map(|connection| {
                    labels.get(match connection {
                        Connection::Local => "model-trial-connection-local",
                        Connection::OpenAi => "model-trial-connection-openai",
                        Connection::Subscription => "model-trial-connection-chatgpt",
                    })
                });
                let effort = format!("{} · {effort}", labels.get("assistant-comparison-effort"));
                let settings = [Some(model.as_str()), connection, Some(effort.as_str())]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join("   /   ");
                document.styled_line(&settings, ReportStyle::Metadata);
            }
            if self.settings_visible {
                document.styled_line(&variant.statistics(labels), ReportStyle::Metadata);
                document.line("");
            }
            document
                .section_headers
                .last_mut()
                .expect("result heading")
                .end = document.text.len();
            if let Some(text) = &variant.text {
                document.styled_line(text, ReportStyle::Prose);
                document.line("");
            }
            if let Some(assessment) = &variant.assessment {
                write_assessment(&mut document, assessment, labels);
            }
        }
        if let Some(verdict) = self
            .verdict
            .as_ref()
            .filter(|verdict| self.settings_visible && self.revealed && !verdict.notes.is_empty())
        {
            document.heading(labels.get("model-trial-notes"), 14.0);
            document.write(&verdict.notes);
        }
        document
    }
}

impl Variant {
    fn statistics(&self, labels: &Labels) -> String {
        let mut measures = Vec::new();
        if let Some(ms) = self.latency_ms.filter(|ms| *ms > 0) {
            let duration = if ms >= 60_000 {
                format!("{} min {:02} s", ms / 60_000, (ms / 1000) % 60)
            } else if ms >= 1000 {
                format!("{} s {:03} ms", ms / 1000, ms % 1000)
            } else {
                format!("{ms} ms")
            };
            measures.push(format!(
                "{} {duration}",
                labels.get("comparison-pdf-duration")
            ));
        }
        if let Some(usage) = &self.usage {
            let total = usage
                .total_tokens
                .or_else(|| usage.input_tokens?.checked_add(usage.output_tokens?));
            for (key, units) in [
                ("chatgpt-usage-input", usage.input_tokens),
                ("chatgpt-usage-output", usage.output_tokens),
                (
                    "comparison-pdf-reasoning-tokens",
                    usage.reasoning_output_tokens,
                ),
                ("comparison-pdf-cached-tokens", usage.cached_input_tokens),
                ("comparison-pdf-total-tokens", total),
            ] {
                if let Some(units) = units {
                    measures.push(format!("{} {units}", labels.get(key)));
                }
            }
        }
        if measures.is_empty() {
            return labels.get("comparison-pdf-statistics-unavailable").into();
        }
        measures.join("  ·  ")
    }
}

fn write_assessment(document: &mut LayoutText, assessment: &Assessment, labels: &Labels) {
    if let Some(score) = assessment.global_score {
        document.write(&format!(
            "{}  {} / 10",
            labels.get("model-trial-overall"),
            f32::from(score) / 10.0,
        ));
    }
    document.write(&assessment.overall);
    if !assessment.complete {
        document.write(labels.get("editorial-partial"));
    }
    if !assessment.recommendations.is_empty() {
        document.heading(labels.get("editorial-recommendations"), 14.0);
    }
    for recommendation in &assessment.recommendations {
        document.heading(&recommendation.title, 12.0);
        document.write(&recommendation.summary);
        if !recommendation.detail.is_empty() {
            document.write(&recommendation.detail);
        }
        if let Some(direction) = &recommendation.direction {
            document.write(direction);
        }
        for reference in &recommendation.references {
            document.write(&format!("« {} »", reference.quote));
        }
    }
    if !assessment.strengths.is_empty() {
        document.heading(labels.get("editorial-strengths"), 14.0);
        for strength in &assessment.strengths {
            document.write(strength);
        }
    }
    for category in &assessment.categories {
        let name = enum_label(labels, "editorial-category", category.category);
        let grade = category.score.map_or_else(
            || enum_label(labels, "editorial-coverage", category.status),
            |score| format!("{} / 10", f32::from(score) / 10.0),
        );
        document.heading(&format!("{name} · {grade}"), 12.0);
        if !category.reason.is_empty() {
            document.write(&category.reason);
        }
    }
}

pub(crate) fn render(report: &Report, labels: &Labels) -> UiResult<Vec<u8>> {
    let manuscript = report.content(labels);
    let mut font_context = FontContext::default();
    let mut layout_context = LayoutContext::<()>::new();
    let mut builder =
        layout_context.ranged_builder(&mut font_context, &manuscript.text, 1.0, false);
    builder.push_default(StyleProperty::FontStack(
        FontFamily::Generic(parley::GenericFamily::SansSerif).into(),
    ));
    builder.push_default(StyleProperty::FontSize(11.0));
    builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(
        1.38,
    )));
    for (range, style) in &manuscript.styles {
        match *style {
            ReportStyle::Heading(size) => {
                builder.push(StyleProperty::FontSize(size), range.clone());
                builder.push(
                    StyleProperty::FontWeight(FontWeight::SEMI_BOLD),
                    range.clone(),
                );
            }
            ReportStyle::Metadata => builder.push(StyleProperty::FontSize(9.5), range.clone()),
            ReportStyle::Prose => {
                builder.push(StyleProperty::FontSize(11.5), range.clone());
                builder.push(
                    StyleProperty::FontStack(
                        FontFamily::Generic(parley::GenericFamily::Serif).into(),
                    ),
                    range.clone(),
                );
            }
        }
    }
    let width = Some(WIDTH - MARGIN * 2.0);
    let mut layout = builder.build(&manuscript.text);
    layout.break_all_lines(width);
    layout.align(width, Alignment::Start, Default::default());
    let mut document = Document::new();
    document.set_metadata(
        Metadata::new()
            .title(report.title(labels).into())
            .creator("Plume".into()),
    );
    let lines = layout.lines().collect::<Vec<_>>();
    let mut fonts = HashMap::new();
    let mut start = 0;
    while start < lines.len() {
        let first = lines[start].metrics();
        let origin = first.baseline - first.ascent;
        let mut end = start
            + 1
            + lines[start + 1..]
                .iter()
                .take_while(|line| {
                    let metrics = line.metrics();
                    metrics.baseline + metrics.descent - origin <= HEIGHT - MARGIN * 2.0
                })
                .count();
        if let Some(next) = lines.get(end) {
            let offset = next.text_range().start;
            if let Some(header) = manuscript
                .section_headers
                .iter()
                .find(|range| range.start < offset && offset <= range.end)
            {
                let keep_from =
                    lines[..end].partition_point(|line| line.text_range().start < header.start);
                if keep_from > start {
                    end = keep_from;
                }
            }
        }
        let mut page = document
            .start_page_with(PageSettings::from_wh(WIDTH, HEIGHT).expect("positive page size"));
        let mut surface = page.surface();
        for line in &lines[start..end] {
            let y = line.metrics().baseline - origin + MARGIN;
            let mut x = MARGIN + line.metrics().offset;
            let offset = line.text_range().start;
            let index = manuscript
                .styles
                .partition_point(|(range, _)| range.end <= offset);
            let style = manuscript
                .styles
                .get(index)
                .filter(|(range, _)| range.contains(&offset));
            let color = match style.map(|(_, style)| style) {
                Some(ReportStyle::Heading(_)) => rgb::Color::new(97, 52, 33),
                Some(ReportStyle::Metadata) => rgb::Color::new(79, 87, 81),
                _ => rgb::Color::new(34, 41, 36),
            };
            surface.set_fill(Some(Fill {
                paint: color.into(),
                ..Default::default()
            }));
            for run in line.runs() {
                let run_font = run.font().clone();
                let (data, id) = run_font.data.into_raw_parts();
                let font = fonts
                    .entry((id, run_font.index))
                    .or_insert_with(|| Font::new(data.into(), run_font.index));
                let font = font
                    .as_ref()
                    .ok_or("A font in the comparison could not be embedded.")?;
                let size = run.font_size();
                let mut glyphs: Vec<KrillaGlyph> = Vec::new();
                for cluster in run.visual_clusters() {
                    if cluster.is_ligature_continuation() {
                        if let Some(glyph) = glyphs.last_mut() {
                            let range = cluster.text_range();
                            glyph.text_range.start = glyph.text_range.start.min(range.start);
                            glyph.text_range.end = glyph.text_range.end.max(range.end);
                        }
                    } else {
                        glyphs.extend(cluster.glyphs().map(|glyph| {
                            KrillaGlyph::new(
                                GlyphId::new(glyph.id),
                                glyph.advance / size,
                                glyph.x / size,
                                glyph.y / size,
                                0.0,
                                cluster.text_range(),
                                None,
                            )
                        }));
                    }
                }
                surface.draw_glyphs(
                    Point::from_xy(x, y),
                    &glyphs,
                    font.clone(),
                    &manuscript.text,
                    size,
                    false,
                );
                x += run.advance();
            }
        }
        surface.finish();
        page.finish();
        start = end;
    }
    document
        .finish()
        .map_err(|error| message(format!("{error:?}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization::Language;
    use serde_json::json;

    #[test]
    fn pdf_paginates_unicode_results_and_omits_blind_settings_and_statistics() {
        let labels = Language::Fr.labels();
        let paragraph = "Maëlle traverse le quai. « Déjà ? » demande Inès.\n\n";
        let long = paragraph.repeat(100);
        let mut fixture = json!({
            "name": "", "title": "Le quai.md", "task": "replace", "instruction": "Raccourcis la transition.",
            "source": "Maëlle traverse le quai pour retrouver Inès.",
            "variants": [
                {"finished": true, "label": "A", "text": long, "configuration": {"model":"secret-a"},
                  "actual_model": "secret-actual", "latency_ms": 8340,
                  "usage": {"input_tokens": 108, "output_tokens": 49, "cached_input_tokens": 16, "reasoning_output_tokens": 7}},
                {"finished": true, "label": "B", "text": "Il pleut sur la gare."},
                {"finished": false, "label": "C", "configuration": {"model":"secret-pending"}, "latency_ms": 0},
            ],
            "revealed": false, "settings_visible": false
        });
        let report: Report = serde_json::from_value(fixture.clone()).unwrap();
        assert!(report.ready());
        let text = report.content(&labels).text;
        assert!(text.contains("Résultat A") && text.contains("Résultat B"));
        assert!(!text.contains("secret") && !text.contains("Résultat C"));
        assert!(text.contains("Texte d’origine\nMaëlle traverse le quai pour retrouver Inès."));
        assert!(text.contains("Résultat A\nMaëlle traverse le quai. « Déjà ?"));
        assert!(text.contains("Résultat B\nIl pleut sur la gare."));
        for label in [
            "Durée",
            "Jetons",
            "Total des jetons",
            "Aucune mesure enregistrée",
        ] {
            assert!(!text.contains(label), "{label}");
        }
        fixture["settings_visible"] = json!(true);
        fixture["variants"][0]["configuration"]["effort"] = json!("medium");
        let named = serde_json::from_value::<Report>(fixture)
            .unwrap()
            .content(&labels)
            .text;
        assert!(named.contains("secret-a → secret-actual   /   Effort · Moyen"));
        assert!(named.find("Résultat A") < named.find("secret-a"));
        assert!(named.find("secret-a") < named.find("Durée 8 s 340 ms"));
        assert!(named.find("Durée 8 s 340 ms") < named.find("Maëlle traverse le quai. « Déjà ?"));
        assert!(named.contains("Jetons en entrée 108") && named.contains("Jetons en sortie 49"));
        assert!(
            named.contains("Jetons de raisonnement 7") && named.contains("Total des jetons 157")
        );
        assert!(named.contains("Aucune mesure enregistrée"));
        assert!(!named.contains("Votre choix"));
        let pdf = render(&report, &labels).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(
            pdf.windows(b"/ToUnicode".len())
                .any(|bytes| bytes == b"/ToUnicode")
        );
        assert!(
            pdf.windows(b"/Type /Page\n".len())
                .filter(|bytes| *bytes == b"/Type /Page\n")
                .count()
                > 1
        );
    }
}
