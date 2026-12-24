use std::fs::File;
use std::io::{Cursor, Read as _};
use std::path::{Component, Path};
use std::sync::Arc;

use git2::{DiffDelta, DiffFile, FileMode, Oid};
use gpui_kit::RenderImage;
use image::{DynamicImage, Frame, ImageDecoder as _, ImageError, ImageFormat, ImageReader, Limits};

use crate::repository::worktree::{ChangeGroup, Worktree};

const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
const MAX_DECODED_BYTES: u64 = 128 * 1024 * 1024;
const MAX_IMAGE_EDGE: u32 = 8192;
const MAX_PREVIEW_EDGE: u32 = 2048;

#[derive(Debug)]
pub struct ImageDiff {
    original: ImageSide,
    modified: ImageSide,
}

impl ImageDiff {
    fn new(original: ImageSide, modified: ImageSide) -> Self {
        Self { original, modified }
    }

    pub fn original(&self) -> &ImageSide {
        &self.original
    }

    pub fn modified(&self) -> &ImageSide {
        &self.modified
    }

    pub fn into_images(self) -> impl Iterator<Item = Arc<RenderImage>> {
        [self.original, self.modified].into_iter().filter_map(|side| match side {
            ImageSide::Ready { image, .. } => Some(image),
            _ => None,
        })
    }
}

#[derive(Debug)]
pub enum ImageSide {
    Missing,
    Unavailable,
    TooLarge,
    Ready { image: Arc<RenderImage>, width: u32, height: u32 },
}

impl ImageSide {
    fn decode(bytes: &[u8]) -> Self {
        match decode_image(bytes) {
            Ok((image, width, height)) => Self::Ready { image: Arc::new(image), width, height },
            Err(ImageError::Limits(_)) => Self::TooLarge,
            Err(_) => Self::Unavailable,
        }
    }

    pub fn is_missing(&self) -> bool {
        matches!(self, Self::Missing)
    }
}

impl Worktree {
    pub fn image_diff(
        &self,
        delta: &DiffDelta<'_>,
        group: Option<ChangeGroup>,
    ) -> Option<ImageDiff> {
        let old = delta.old_file();
        let new = delta.new_file();
        if ![&old, &new].into_iter().any(|file| {
            is_regular(file)
                && file
                    .path()
                    .and_then(Path::extension)
                    .and_then(ImageFormat::from_extension)
                    .is_some_and(supported_format)
        }) {
            return None;
        }
        let original = self.preview_blob(old);
        let modified = match group {
            Some(ChangeGroup::Unstaged) if new.exists() && is_regular(&new) => {
                new.path().map_or(ImageSide::Unavailable, |path| self.preview_workdir(path))
            },
            _ => self.preview_blob(new),
        };
        Some(ImageDiff::new(original, modified))
    }

    fn preview_blob(&self, file: DiffFile<'_>) -> ImageSide {
        if !file.exists() {
            return ImageSide::Missing;
        }
        if !is_regular(&file) || file.id().is_zero() {
            return ImageSide::Unavailable;
        }
        self.decode_blob(file.id()).unwrap_or(ImageSide::Unavailable)
    }

    fn decode_blob(&self, id: Oid) -> Result<ImageSide, git2::Error> {
        let odb = self.repository.odb()?;
        let (size, _) = odb.read_header(id)?;
        if size > MAX_FILE_BYTES {
            return Ok(ImageSide::TooLarge);
        }
        let blob = self.repository.find_blob(id)?;
        Ok(ImageSide::decode(blob.content()))
    }

    fn preview_workdir(&self, path: impl AsRef<Path>) -> ImageSide {
        let path = path.as_ref();
        if path.as_os_str().is_empty()
            || path.components().any(|part| !matches!(part, Component::Normal(_)))
        {
            return ImageSide::Unavailable;
        }
        let path = self.root.join(path);
        if !path.is_file() {
            return ImageSide::Unavailable;
        }
        let Ok(file) = File::open(path) else {
            return ImageSide::Unavailable;
        };
        let limit = MAX_FILE_BYTES as u64;
        match file.metadata() {
            Ok(metadata) if metadata.is_file() && metadata.len() > limit => {
                return ImageSide::TooLarge;
            },
            Ok(metadata) if metadata.is_file() => {},
            _ => return ImageSide::Unavailable,
        }
        let mut bytes = Vec::new();
        match file.take(limit + 1).read_to_end(&mut bytes) {
            Ok(size) if size > MAX_FILE_BYTES => ImageSide::TooLarge,
            Ok(_) => ImageSide::decode(&bytes),
            Err(_) => ImageSide::Unavailable,
        }
    }
}

fn is_regular(file: &DiffFile<'_>) -> bool {
    matches!(file.mode(), FileMode::Blob | FileMode::BlobExecutable | FileMode::BlobGroupWritable)
}

fn supported_format(format: ImageFormat) -> bool {
    matches!(
        format,
        ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::WebP
            | ImageFormat::Gif
            | ImageFormat::Bmp
            | ImageFormat::Ico
            | ImageFormat::Tiff
    )
}

fn decode_image(bytes: &[u8]) -> Result<(RenderImage, u32, u32), ImageError> {
    let format = image::guess_format(bytes)?;
    if !supported_format(format) {
        return Err(ImageError::Unsupported(image::error::ImageFormatHint::Exact(format).into()));
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    limits.check_dimensions(width, height)?;
    limits.reserve(decoder.total_bytes().max(u64::from(width) * u64::from(height) * 4))?;
    decoder.set_limits(limits)?;
    let orientation = decoder.orientation()?;
    let mut decoded = DynamicImage::from_decoder(decoder)?;
    decoded.apply_orientation(orientation);
    let (width, height) = (decoded.width(), decoded.height());
    if width.max(height) > MAX_PREVIEW_EDGE {
        decoded = decoded.resize(
            MAX_PREVIEW_EDGE,
            MAX_PREVIEW_EDGE,
            image::imageops::FilterType::Triangle,
        );
    }
    let mut pixels = decoded.into_rgba8();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok((RenderImage::new([Frame::new(pixels)]), width, height))
}
