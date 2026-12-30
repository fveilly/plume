//! The images an author puts on the pages of the Story Bible.
//!
//! An image keeps the bytes it came with, in a file named after them, so two pages can show the
//! same one. The list beside them says which pages show which images, in what order and with
//! what caption. A file goes away with the last page that shows it.

use crate::{
    CatalogError, Error, Project, Result,
    artifact::FormatVersion,
    merge::{MergeSource, Relabel},
    storage::{self, MAX_METADATA_BYTES},
    write_json,
};
use narrative_core::ContentHash;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::PathBuf,
};
use uuid::Uuid;

pub(crate) const IMAGES: &str = "bible/images";
pub(crate) const LIST: &str = "bible/images.json";
const MAX_IMAGE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_IMAGES: usize = 60;
const MAX_CAPTION_CHARS: usize = 300;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PageImage {
    pub file: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub caption: String,
}

/// An image as the author leaves it on a page.
pub struct ImageEdit {
    pub image: ImageSource,
    pub caption: String,
}

pub enum ImageSource {
    /// One the page shows already.
    Kept(String),
    New(Vec<u8>),
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ImageList {
    schema_version: FormatVersion<1>,
    pages: BTreeMap<Uuid, Vec<PageImage>>,
}

impl ImageList {
    fn is_used(&self, file: &str) -> bool {
        self.pages
            .values()
            .flatten()
            .any(|image| image.file == file)
    }
}

/// The media type of a bitmap that Plume can show, from its first bytes.
pub fn bitmap_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

fn file_name(bytes: &[u8]) -> Result<String> {
    let extension = bitmap_type(bytes)
        .filter(|_| bytes.len() as u64 <= MAX_IMAGE_BYTES)
        .and_then(|media| media.strip_prefix("image/"))
        .ok_or(CatalogError::InvalidImage)?;
    Ok(format!("{}.{extension}", ContentHash::of(bytes)))
}

impl Project {
    /// The images of a page, then those of the pages that joined it.
    pub fn page_images(&self, page: Uuid) -> Result<Vec<PageImage>> {
        Ok(images_of(
            &self.image_list()?,
            page,
            &self.retired_pages()?.all_of(page),
        ))
    }

    /// The bytes of an image. None when its file is gone.
    pub fn page_image(&self, file: &str) -> Result<Option<Vec<u8>>> {
        let path = self.image_path(file)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        storage::read(&path, MAX_IMAGE_BYTES).map(Some)
    }

    /// Leaves a page with these images. `shown` are the ones the author saw: any other one was
    /// added meanwhile and stays.
    pub fn set_page_images(
        &self,
        page: Uuid,
        shown: &[String],
        edits: Vec<ImageEdit>,
    ) -> Result<()> {
        let _lock = self.lock()?;
        self.catalog_entity(page, None)?;
        let retired = self.retired_pages()?;
        if retired.get(page).is_some() {
            return Err(CatalogError::UnknownEntity(page).into());
        }
        let pages = retired.all_of(page);
        let mut list = self.image_list()?;
        let known = images_of(&list, page, &pages);

        let mut images: Vec<PageImage> = Vec::new();
        let mut new = Vec::new();
        for ImageEdit { image, caption } in edits {
            let file = match image {
                ImageSource::Kept(file) => {
                    if known.iter().all(|image| image.file != file) {
                        return Err(CatalogError::UnknownImage.into());
                    }
                    file
                }
                ImageSource::New(bytes) => {
                    let file = file_name(&bytes)?;
                    new.push((file.clone(), bytes));
                    file
                }
            };
            if images.iter().all(|image| image.file != file) {
                let words: Vec<_> = caption.split_whitespace().collect();
                let caption = words.join(" ").chars().take(MAX_CAPTION_CHARS).collect();
                images.push(PageImage { file, caption });
            }
        }
        let is_kept = |file: &str| images.iter().any(|image| image.file == file);
        let removed: HashSet<_> = shown
            .iter()
            .filter(|file| !is_kept(file))
            .cloned()
            .collect();
        let later: Vec<_> = known
            .into_iter()
            .filter(|image| !is_kept(&image.file) && !removed.contains(&image.file))
            .collect();
        images.extend(later);
        if images.len() > MAX_IMAGES {
            return Err(CatalogError::TooManyImages.into());
        }

        storage::mkdir(&self.path("bible")?)?;
        storage::mkdir(&self.path(IMAGES)?)?;
        for (file, bytes) in new {
            self.keep_image(&file, &bytes)?;
        }
        // A page that joined this one would bring a removed image back.
        for joined in &pages {
            if let Some(images) = list.pages.get_mut(joined) {
                images.retain(|image| !removed.contains(&image.file));
            }
        }
        list.pages.insert(page, images);
        self.write_image_list(&mut list)?;
        for file in removed.iter().filter(|file| !list.is_used(file)) {
            // The page no longer shows it, so a file that cannot be deleted now does no harm.
            let _ = fs::remove_file(self.image_path(file)?);
        }
        Ok(())
    }

    /// Takes the images of several books, after those of the project itself.
    pub(crate) fn absorb_images(&self, sources: &[MergeSource], relabel: &Relabel) -> Result<()> {
        let mut list = sources[0].project.image_list()?;
        let mut is_changed = false;
        for source in &sources[1..] {
            for (page, images) in source.project.image_list()?.pages {
                let page = relabel.ids.get(&page).copied().unwrap_or(page);
                for image in images {
                    let Some(bytes) = source.project.page_image(&image.file)? else {
                        continue;
                    };
                    let known = list.pages.entry(page).or_default();
                    if known.iter().any(|known| known.file == image.file) {
                        continue;
                    }
                    storage::mkdir(&self.path("bible")?)?;
                    storage::mkdir(&self.path(IMAGES)?)?;
                    self.keep_image(&image.file, &bytes)?;
                    known.push(image);
                    is_changed = true;
                }
            }
        }
        if is_changed {
            self.write_image_list(&mut list)?;
        }
        Ok(())
    }

    fn image_list(&self) -> Result<ImageList> {
        let path = self.checked_file_path(LIST)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(ImageList::default());
        }
        Ok(serde_json::from_slice(&storage::read(
            &path,
            MAX_METADATA_BYTES,
        )?)?)
    }

    fn write_image_list(&self, list: &mut ImageList) -> Result<()> {
        list.pages.retain(|_, images| !images.is_empty());
        let path = self.checked_file_path(LIST)?;
        write_json(&path, list, storage::metadata(&path)?.is_some())?;
        storage::sync_parent(&path)
    }

    fn keep_image(&self, file: &str, bytes: &[u8]) -> Result<()> {
        let path = self.image_path(file)?;
        if storage::metadata(&path)?.is_some() {
            return Ok(());
        }
        storage::write(&path, bytes, false)
    }

    /// Refuses every name that Plume does not give an image.
    fn image_path(&self, file: &str) -> Result<PathBuf> {
        let is_ours = file.split_once('.').is_some_and(|(hash, extension)| {
            hash.parse::<ContentHash>().is_ok()
                && ["png", "jpeg", "gif", "webp"].contains(&extension)
        });
        if !is_ours {
            return Err(Error::UnsafePath(file.into()));
        }
        self.checked_file_path(&format!("{IMAGES}/{file}"))
    }
}

fn images_of(list: &ImageList, page: Uuid, pages: &HashSet<Uuid>) -> Vec<PageImage> {
    let joined = list
        .pages
        .iter()
        .filter(|(id, _)| **id != page && pages.contains(id));
    let mut images: Vec<PageImage> = Vec::new();
    for image in list
        .pages
        .get(&page)
        .into_iter()
        .chain(joined.map(|(_, images)| images))
        .flatten()
    {
        if images.iter().all(|known| known.file != image.file) {
            images.push(image.clone());
        }
    }
    images
}
