use narrative_core::ContentHash;
use pulldown_cmark::{Event, Parser, Tag};
use std::ops::Range;
use uuid::Uuid;

use crate::{Block, BlockKind, Scene};

pub(crate) fn valid_separator(separator: &str) -> bool {
    !separator.contains(['\n', '\r'])
        && separator.trim() == separator
        && matches!(
            Parser::new(separator).into_offset_iter().next(),
            Some((Event::Rule, range)) if range == (0..separator.len())
        )
}

pub(crate) fn parse(source: &str, separator: &str) -> Vec<Scene> {
    let markdown = source.strip_prefix('\u{feff}').unwrap_or(source);
    let offset = source.len() - markdown.len();
    let mut scene_start = 0;
    let mut scenes = Vec::new();
    let mut blocks = Vec::new();
    let mut depth = 0;
    let mut outer_list = false;

    for (event, range) in Parser::new(markdown).into_offset_iter() {
        let range = (range.start + offset)..(range.end + offset);
        match event {
            Event::Start(tag) => {
                if depth == 0 {
                    if let Some(kind) = outer_block(&tag) {
                        blocks.push(block(kind, range, source));
                    }
                    outer_list = matches!(tag, Tag::List(_));
                } else if depth == 1 && outer_list && matches!(tag, Tag::Item) {
                    blocks.push(block(BlockKind::ListItem, range, source));
                }
                depth += 1;
            }
            Event::End(_) => depth -= 1,
            Event::Rule if depth == 0 => {
                if source[range.clone()].trim_matches([' ', '\t', '\r', '\n']) == separator {
                    finish_scene(&mut scenes, &mut blocks, scene_start..range.start, source);
                    scene_start = range.end;
                } else {
                    blocks.push(block(BlockKind::ThematicBreak, range, source));
                }
            }
            _ => {}
        }
    }

    finish_scene(&mut scenes, &mut blocks, scene_start..source.len(), source);
    if scenes.is_empty() {
        scenes.push(scene(scene_start..source.len(), source, Vec::new()));
    }
    scenes
}

fn outer_block(tag: &Tag<'_>) -> Option<BlockKind> {
    match tag {
        Tag::Heading { .. } => Some(BlockKind::Heading),
        Tag::Paragraph => Some(BlockKind::Paragraph),
        Tag::BlockQuote(_) => Some(BlockKind::Quote),
        Tag::CodeBlock(_) => Some(BlockKind::Code),
        Tag::HtmlBlock => Some(BlockKind::Html),
        _ => None,
    }
}

fn block(kind: BlockKind, range: Range<usize>, source: &str) -> Block {
    Block {
        id: Uuid::new_v4(),
        kind,
        sha256: ContentHash::of(source[range.clone()].as_bytes()),
        byte_range: range.into(),
    }
}

fn finish_scene(
    scenes: &mut Vec<Scene>,
    blocks: &mut Vec<Block>,
    range: Range<usize>,
    source: &str,
) {
    if has_scene_text(&source[range.clone()]) {
        scenes.push(scene(range, source, std::mem::take(blocks)));
    }
}

pub(crate) fn has_scene_text(source: &str) -> bool {
    !source.trim_start_matches('\u{feff}').trim().is_empty()
}

pub(crate) fn scene(range: Range<usize>, source: &str, blocks: Vec<Block>) -> Scene {
    Scene {
        id: Uuid::new_v4(),
        sha256: ContentHash::of(source[range.clone()].as_bytes()),
        byte_range: range.into(),
        blocks,
    }
}
