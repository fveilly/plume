use crate::{Block, Error, Result, Revision, Scene, markdown, scene_layout};
use narrative_core::{ByteRange, ContentHash};
use uuid::Uuid;

pub(super) struct Draft {
    pub index: usize,
    pub insertion: ByteRange,
    pub text: String,
    pub scenes: Vec<Scene>,
    pub manual_starts: Option<Vec<Uuid>>,
}

pub(super) fn position(base: &Revision, after: Option<Uuid>) -> Result<usize> {
    after.map_or(Ok(0), |id| {
        base.scenes
            .iter()
            .position(|scene| scene.id == id)
            .map(|index| index + 1)
            .ok_or(Error::InvalidCreationTarget)
    })
}

pub(super) fn insert(
    source: &str,
    base: &Revision,
    index: usize,
    scene_id: Uuid,
    body: &str,
) -> Result<Draft> {
    let placeholder = base.scenes.len() == 1
        && base.scenes[0].blocks.is_empty()
        && base.scenes[0]
            .byte_range
            .slice(source)
            .is_some_and(|text| !markdown::has_scene_text(text));
    let previous = if placeholder {
        &[]
    } else {
        base.scenes.as_slice()
    };
    let index = if placeholder { 0 } else { index };
    if index > previous.len() || base.scenes.iter().any(|scene| scene.id == scene_id) {
        return Err(Error::InvalidCreationTarget);
    }
    let body_scenes = markdown::parse(body, &base.scene_separator);
    let [body_scene] = body_scenes.as_slice() else {
        return Err(Error::InvalidCreatedScene);
    };
    if body_scene.byte_range != (0..body.len()).into() || body_scene.blocks.is_empty() {
        return Err(Error::InvalidCreatedScene);
    }

    let manual = base.manual_scene_starts.is_some();
    let offset = if previous.is_empty() {
        source.len()
    } else if index == 0 {
        previous[0]
            .byte_range
            .start
            .max(if source.starts_with('\u{feff}') {
                '\u{feff}'.len_utf8()
            } else {
                0
            })
    } else if manual {
        previous
            .get(index)
            .map_or(source.len(), |scene| scene.byte_range.start)
    } else {
        previous[index - 1].byte_range.end
    };
    let before = source.get(..offset).ok_or(Error::InvalidCreatedScene)?;
    let after = source.get(offset..).ok_or(Error::InvalidCreatedScene)?;
    let eol = line_ending(source, body);
    let mut inserted = String::new();
    if index != 0 || previous.is_empty() {
        separate(&mut inserted, before, eol);
    }
    if index != 0 && !manual {
        inserted.push_str(&base.scene_separator);
        inserted.push_str(eol);
        inserted.push_str(eol);
    }
    let body_start = offset + inserted.len();
    inserted.push_str(body);
    if !after.is_empty() {
        separate(&mut inserted, body, eol);
    }
    if index == 0 && !previous.is_empty() && !manual {
        inserted.push_str(&base.scene_separator);
        inserted.push_str(eol);
        inserted.push_str(eol);
    }
    let text = format!("{before}{inserted}{after}");
    let end = offset + inserted.len();
    let project_start = |byte: usize| byte + if byte >= offset { inserted.len() } else { 0 };
    let project_block = |block: &Block| {
        let start = project_start(block.byte_range.start);
        (start..start + (block.byte_range.end - block.byte_range.start)).into()
    };

    let mut scenes = markdown::parse(&text, &base.scene_separator);
    if manual {
        let mut starts = previous
            .iter()
            .map(|scene| {
                scene
                    .blocks
                    .first()
                    .map(|block| project_start(block.byte_range.start))
            })
            .collect::<Vec<_>>();
        starts.insert(
            index,
            Some(body_start + body_scene.blocks[0].byte_range.start),
        );
        let cuts = starts
            .into_iter()
            .skip(1)
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::InvalidCreatedScene)?;
        scenes = scene_layout::partition(&text, scenes, cuts)?;
    }
    if scenes.len() != previous.len() + 1 {
        return Err(Error::InvalidCreatedScene);
    }
    for (position, new) in scenes.iter_mut().enumerate() {
        if position == index {
            verify_blocks(
                &text,
                &body_scene.blocks,
                &mut new.blocks,
                body_start + body.len(),
                |block| {
                    (body_start + block.byte_range.start..body_start + block.byte_range.end).into()
                },
                false,
            )?;
            new.id = scene_id;
        } else {
            let old = &previous[position - usize::from(position > index)];
            verify_blocks(
                &text,
                &old.blocks,
                &mut new.blocks,
                offset,
                project_block,
                true,
            )?;
            new.id = old.id;
        }
    }
    let manual_starts = if manual {
        Some(
            scenes
                .iter()
                .skip(1)
                .map(|scene| scene.blocks.first().map(|block| block.id))
                .collect::<Option<Vec<_>>>()
                .ok_or(Error::InvalidCreatedScene)?,
        )
    } else {
        None
    };
    Ok(Draft {
        index,
        insertion: (offset..end).into(),
        text,
        scenes,
        manual_starts,
    })
}

fn verify_blocks(
    text: &str,
    original: &[Block],
    actual: &mut [Block],
    inserted_at: usize,
    project: impl Fn(&Block) -> ByteRange,
    preserve_ids: bool,
) -> Result<()> {
    if original.len() != actual.len() {
        return Err(Error::InvalidCreatedScene);
    }
    for (before, after) in original.iter().zip(actual) {
        let expected = project(before);
        let range = after.byte_range;
        let valid_end = range.end == expected.end
            || (expected.end == inserted_at
                && matches!(
                    text.get(expected.end..range.end),
                    Some("\n" | "\r\n" | "\r")
                ));
        if range.start != expected.start
            || !valid_end
            || before.kind != after.kind
            || expected
                .slice(text)
                .is_none_or(|bytes| ContentHash::of(bytes.as_bytes()) != before.sha256)
        {
            return Err(Error::InvalidCreatedScene);
        }
        if preserve_ids {
            after.id = before.id;
        }
    }
    Ok(())
}

fn line_ending(source: &str, body: &str) -> &'static str {
    if let Some(after) = [source, body]
        .iter()
        .find_map(|s| s.find(['\n', '\r']).map(|offset| &s[offset..]))
    {
        if after.starts_with("\r\n") {
            return "\r\n";
        }
        if after.starts_with('\r') {
            return "\r";
        }
    }
    "\n"
}

fn separate(output: &mut String, previous: &str, eol: &str) {
    let previous = previous.strip_prefix('\u{feff}').unwrap_or(previous);
    if previous.is_empty() {
        return;
    }
    let padding = if eol == "\n" && previous.ends_with('\r') {
        "\r\n"
    } else {
        eol
    };
    let mut tail = previous;
    for _ in 0..2 {
        if let Some(rest) = tail
            .strip_suffix("\r\n")
            .or_else(|| tail.strip_suffix(['\n', '\r']))
        {
            tail = rest;
        } else {
            output.push_str(padding);
            tail = "";
        }
    }
}
