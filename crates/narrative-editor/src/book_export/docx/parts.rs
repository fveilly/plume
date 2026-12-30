//! The files of a Word document besides the text. The order of the elements is that of the format,
//! which Word insists on.

use super::{BULLETS, LIST_STEP, escape};
use std::fmt::Write;

const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const NAMES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

pub(super) const CONTENT_TYPES: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
    r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
    r#"<Default Extension="xml" ContentType="application/xml"/>"#,
    r#"<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>"#,
    r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
    r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#,
    r#"<Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>"#,
    r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>"#,
    r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/>"#,
    r#"<Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/>"#,
    "</Types>"
);

pub(super) const ROOT_LINKS: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    r#"<Relationship Id="document" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>"#,
    r#"<Relationship Id="properties" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>"#,
    "</Relationships>"
);

/// Compatibility mode 15 is that of the versions since 2013. Without it Word opens the file as an
/// old one.
pub(super) const SETTINGS: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    r#"<w:defaultTabStop w:val="720"/>"#,
    r#"<w:footnotePr><w:footnote w:id="-1"/><w:footnote w:id="0"/></w:footnotePr>"#,
    r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat>"#,
    "</w:settings>"
);

/// The number of the page.
pub(super) const FOOTER: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    r#"<w:p><w:pPr><w:pStyle w:val="Footer"/></w:pPr>"#,
    r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t>2</w:t></w:r></w:fldSimple></w:p></w:ftr>"#
);

const RELATIONSHIPS: &str =
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#;
const KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

pub(super) fn properties(title: &str, language: &str) -> String {
    format!(
        r#"{HEAD}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title><dc:language>{}</dc:language></cp:coreProperties>"#,
        escape(title),
        escape(language)
    )
}

/// The addresses that the text leads to. The notes have a list of their own, and both get all.
pub(super) fn links(targets: &[String]) -> String {
    let mut out = String::new();
    for (index, target) in targets.iter().enumerate() {
        let _ = write!(
            out,
            r#"<Relationship Id="link{}" Type="{KIND}/hyperlink" Target="{}" TargetMode="External"/>"#,
            index + 1,
            escape(target)
        );
    }
    out
}

pub(super) fn note_links(links: &str) -> String {
    format!("{HEAD}{RELATIONSHIPS}{links}</Relationships>")
}

pub(super) fn document_links(links: &str) -> String {
    let mut out = format!("{HEAD}{RELATIONSHIPS}");
    for (name, file) in [
        ("styles", "styles"),
        ("settings", "settings"),
        ("numbering", "numbering"),
        ("footnotes", "footnotes"),
        ("footer", "footer1"),
    ] {
        let _ = write!(
            out,
            r#"<Relationship Id="{name}" Type="{KIND}/{name}" Target="{file}.xml"/>"#
        );
    }
    out + links + "</Relationships>"
}

/// The countries that print on Letter paper. The others use A4.
fn is_letter(language: &str) -> bool {
    const REGIONS: [&str; 7] = ["US", "CA", "MX", "CO", "CL", "PH", "VE"];
    language == "en" || language.split('-').skip(1).any(|it| REGIONS.contains(&it))
}

pub(super) fn document(body: &str, language: &str) -> String {
    let (width, height, margin) = if is_letter(language) {
        (12240, 15840, 1440)
    } else {
        (11906, 16838, 1418)
    };
    // The page of the title has no number.
    format!(
        r#"{HEAD}<w:document {NAMES}><w:body>{body}<w:sectPr><w:footerReference w:type="default" r:id="footer"/><w:pgSz w:w="{width}" w:h="{height}"/><w:pgMar w:top="{margin}" w:right="{margin}" w:bottom="{margin}" w:left="{margin}" w:header="709" w:footer="709" w:gutter="0"/><w:titlePg/></w:sectPr></w:body></w:document>"#
    )
}

pub(super) fn footnotes(notes: &[String]) -> String {
    let mut out = format!(
        r#"{HEAD}<w:footnotes {NAMES}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"#
    );
    for (index, note) in notes.iter().enumerate() {
        let _ = write!(
            out,
            r#"<w:footnote w:id="{}">{note}</w:footnote>"#,
            index + 1
        );
    }
    out + "</w:footnotes>"
}

/// The first list is that of the bullets, and each numbered one starts at its own number.
pub(super) fn numbering(lists: &[(usize, u64)]) -> String {
    let mut out = format!("{HEAD}<w:numbering {NAMES}>");
    for (id, kind) in ["bullet", "decimal"].into_iter().enumerate() {
        let _ = write!(
            out,
            r#"<w:abstractNum w:abstractNumId="{id}"><w:multiLevelType w:val="hybridMultilevel"/>"#
        );
        for level in 0..9 {
            let sign = match kind {
                "bullet" => "•".to_owned(),
                _ => format!("%{}.", level + 1),
            };
            let _ = write!(
                out,
                r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="{kind}"/><w:lvlText w:val="{sign}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{}" w:hanging="360"/></w:pPr></w:lvl>"#,
                LIST_STEP * (level + 1)
            );
        }
        out += "</w:abstractNum>";
    }
    let _ = write!(
        out,
        r#"<w:num w:numId="{BULLETS}"><w:abstractNumId w:val="0"/></w:num>"#
    );
    for (index, (level, first)) in lists.iter().enumerate() {
        let _ = write!(
            out,
            r#"<w:num w:numId="{}"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="{level}"><w:startOverride w:val="{first}"/></w:lvlOverride></w:num>"#,
            BULLETS + 1 + index
        );
    }
    out + "</w:numbering>"
}

pub(super) fn table_start(columns: usize) -> String {
    let mut out = String::from(r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblBorders>"#);
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        let _ = write!(
            out,
            r#"<w:{side} w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#
        );
    }
    out += "</w:tblBorders></w:tblPr><w:tblGrid>";
    let width = 9000 / columns.max(1);
    for _ in 0..columns {
        let _ = write!(out, r#"<w:gridCol w:w="{width}"/>"#);
    }
    out + "</w:tblGrid>"
}

/// A style of paragraph: its place, then its letters.
fn style(id: &str, name: &str, next: &str, paragraph: &str, letters: &str) -> String {
    format!(
        r#"<w:style w:type="paragraph" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/><w:next w:val="{next}"/><w:qFormat/><w:pPr>{paragraph}</w:pPr><w:rPr>{letters}</w:rPr></w:style>"#
    )
}

/// The page of a manuscript as publishers ask for it: a readable letter, wide lines and indents.
pub(super) fn styles(language: &str, has_volumes: bool) -> String {
    let mut out = format!(
        r#"{HEAD}<w:styles {NAMES}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:eastAsia="Times New Roman" w:hAnsi="Times New Roman" w:cs="Times New Roman"/><w:sz w:val="24"/><w:szCs w:val="24"/><w:lang w:val="{0}" w:eastAsia="{0}"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style><w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/></w:style>"#,
        escape(language)
    );
    out += &style(
        "BodyText",
        "Body Text",
        "BodyText",
        r#"<w:spacing w:line="360" w:lineRule="auto"/><w:ind w:firstLine="425"/>"#,
        "",
    );
    out += &style(
        "Title",
        "Title",
        "BodyText",
        r#"<w:spacing w:before="4800" w:after="480"/><w:jc w:val="center"/>"#,
        r#"<w:b/><w:sz w:val="52"/><w:szCs w:val="52"/>"#,
    );
    for level in 1..=6 {
        let chapter = if has_volumes { 2 } else { 1 };
        let (own, size) = match level {
            _ if level < chapter => (
                r#"<w:pageBreakBefore/><w:spacing w:before="4800" w:after="480"/><w:jc w:val="center"/>"#,
                44,
            ),
            _ if level == chapter => (
                r#"<w:pageBreakBefore/><w:spacing w:before="960" w:after="600"/><w:jc w:val="center"/>"#,
                32,
            ),
            _ if level == chapter + 1 => (r#"<w:spacing w:before="480" w:after="240"/>"#, 28),
            _ => (r#"<w:spacing w:before="360" w:after="180"/>"#, 24),
        };
        // The outline makes the chapters stand in the navigation pane.
        let (before, align) = own.split_at(own.find("<w:jc").unwrap_or(own.len()));
        out += &style(
            &format!("Heading{level}"),
            &format!("heading {level}"),
            "BodyText",
            &format!(
                r#"<w:keepNext/><w:keepLines/>{before}{align}<w:outlineLvl w:val="{}"/>"#,
                level - 1
            ),
            &format!(r#"<w:b/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/>"#),
        );
    }
    let others = [
        (
            "SceneBreak",
            "Scene Break",
            "BodyText",
            r#"<w:spacing w:before="240" w:after="240"/><w:jc w:val="center"/>"#,
            "",
        ),
        (
            "Quote",
            "Quote",
            "Quote",
            r#"<w:spacing w:line="360" w:lineRule="auto"/><w:ind w:left="567" w:right="567"/>"#,
            "",
        ),
        (
            "ListParagraph",
            "List Paragraph",
            "ListParagraph",
            r#"<w:spacing w:line="360" w:lineRule="auto"/><w:ind w:left="720"/>"#,
            "",
        ),
        (
            "CodeBlock",
            "Code Block",
            "BodyText",
            r#"<w:spacing w:before="120" w:after="120"/>"#,
            r#"<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New" w:cs="Courier New"/><w:sz w:val="20"/><w:szCs w:val="20"/>"#,
        ),
        ("TableText", "Table Text", "TableText", "", ""),
        (
            "FootnoteText",
            "footnote text",
            "FootnoteText",
            "",
            r#"<w:sz w:val="20"/><w:szCs w:val="20"/>"#,
        ),
        (
            "Footer",
            "footer",
            "Footer",
            r#"<w:jc w:val="center"/>"#,
            "",
        ),
    ];
    for (id, name, next, paragraph, letters) in others {
        out += &style(id, name, next, paragraph, letters);
    }
    for (id, name, letters) in [
        (
            "FootnoteReference",
            "footnote reference",
            r#"<w:vertAlign w:val="superscript"/>"#,
        ),
        (
            "Hyperlink",
            "Hyperlink",
            r#"<w:color w:val="0563C1"/><w:u w:val="single"/>"#,
        ),
        (
            "CodeText",
            "Code Text",
            r#"<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New" w:cs="Courier New"/>"#,
        ),
    ] {
        let _ = write!(
            out,
            r#"<w:style w:type="character" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="DefaultParagraphFont"/><w:rPr>{letters}</w:rPr></w:style>"#
        );
    }
    out + "</w:styles>"
}
