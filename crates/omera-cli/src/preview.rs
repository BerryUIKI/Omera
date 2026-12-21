//! Bounded preview rendering for CLI/MCP thumbnail and contact-sheet tools.
//!
//! Previews are read-only with respect to the library database and source
//! media: the database is never written, source images are only decoded, and
//! the only optional write is the caller's explicit CLI `--out` file. Existing
//! desktop thumbnail-cache files are reused read-only when present.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use omera_domain::ImageFile;

use crate::error::CliError;

pub const DEFAULT_THUMBNAIL_EDGE: u32 = 512;
pub const MAX_THUMBNAIL_EDGE: u32 = 512;
pub const MIN_THUMBNAIL_EDGE: u32 = 16;
pub const MAX_THUMBNAIL_BYTES: usize = 2 * 1024 * 1024;

pub const DEFAULT_CONTACT_SHEET_EDGE: u32 = 2048;
pub const MAX_CONTACT_SHEET_EDGE: u32 = 2048;
pub const MIN_CONTACT_SHEET_EDGE: u32 = 128;
pub const MAX_CONTACT_SHEET_BYTES: usize = 6 * 1024 * 1024;
pub const DEFAULT_CONTACT_SHEET_COLUMNS: usize = 4;
pub const MAX_CONTACT_SHEET_COLUMNS: usize = 8;
pub const MAX_CONTACT_SHEET_IMAGES: usize = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewFormat {
    Png,
    Jpeg,
    Webp,
}

impl PreviewFormat {
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "webp" => Some(Self::Webp),
            _ => None,
        }
    }

    pub fn from_path(path: &Path) -> Result<Self, CliError> {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default();
        Self::from_extension(extension).ok_or_else(|| {
            CliError::usage(format!(
                "unsupported preview output extension for '{}'; use .png, .jpg/.jpeg or .webp",
                path.display()
            ))
        })
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Webp => "webp",
        }
    }

    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RenderedImage {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub format: PreviewFormat,
}

impl RenderedImage {
    pub fn mime_type(&self) -> &'static str {
        self.format.mime_type()
    }
}

#[derive(Debug, Clone)]
pub struct ContactSheetImage {
    pub image: RenderedImage,
    pub columns: usize,
    pub rows: usize,
    pub cell_size: u32,
    pub margin: u32,
    pub gap: u32,
    pub tiles: Vec<ContactSheetTile>,
}

#[derive(Debug, Clone)]
pub struct ContactSheetTile {
    /// 1-based number printed on the tile and returned in the index mapping.
    pub index: usize,
    /// Cell rectangle on the contact sheet in pixels.
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub fn validate_thumbnail_edge(edge: u32) -> Result<u32, CliError> {
    if edge < MIN_THUMBNAIL_EDGE {
        return Err(CliError::usage(format!(
            "max edge must be between {MIN_THUMBNAIL_EDGE} and {MAX_THUMBNAIL_EDGE}"
        )));
    }
    if edge > MAX_THUMBNAIL_EDGE {
        return Err(CliError::payload_too_large(format!(
            "thumbnail max edge is capped at {MAX_THUMBNAIL_EDGE} px"
        )));
    }
    Ok(edge)
}

pub fn validate_contact_sheet_edge(edge: u32) -> Result<u32, CliError> {
    if edge < MIN_CONTACT_SHEET_EDGE {
        return Err(CliError::usage(format!(
            "max edge must be between {MIN_CONTACT_SHEET_EDGE} and {MAX_CONTACT_SHEET_EDGE}"
        )));
    }
    if edge > MAX_CONTACT_SHEET_EDGE {
        return Err(CliError::payload_too_large(format!(
            "contact sheet max edge is capped at {MAX_CONTACT_SHEET_EDGE} px"
        )));
    }
    Ok(edge)
}

pub fn validate_contact_sheet_columns(columns: usize) -> Result<usize, CliError> {
    if columns == 0 || columns > MAX_CONTACT_SHEET_COLUMNS {
        return Err(CliError::usage(format!(
            "columns must be between 1 and {MAX_CONTACT_SHEET_COLUMNS}"
        )));
    }
    Ok(columns)
}

pub fn truncate_text(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        value.to_string()
    } else {
        let mut truncated: String = value.chars().take(max_chars).collect();
        truncated.push('…');
        truncated
    }
}

/// Brief prompt text used in contact-sheet index mappings.
pub fn preview_prompt(file: &ImageFile) -> Option<String> {
    file.metadata
        .as_ref()
        .and_then(|metadata| metadata.prompt.as_deref())
        .map(|prompt| truncate_text(prompt.trim(), 120))
        .filter(|prompt| !prompt.is_empty())
}

/// Brief model/prompt label used in contact-sheet index mappings.
pub fn preview_label(file: &ImageFile) -> String {
    let model = file
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.model_name.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let prompt = preview_prompt(file);
    let label = match (model, prompt.as_deref()) {
        (Some(model), Some(prompt)) => format!("{model} · {prompt}"),
        (Some(model), None) => model.to_string(),
        (None, Some(prompt)) => prompt.to_string(),
        (None, None) => "untitled".to_string(),
    };
    truncate_text(&label, 140)
}

/// Refuse NSFW previews unless the caller explicitly opted in.
pub fn ensure_preview_nsfw_allowed(
    files: &[ImageFile],
    include_nsfw: bool,
) -> Result<(), CliError> {
    if include_nsfw || !files.iter().any(|file| file.is_nsfw) {
        return Ok(());
    }
    Err(CliError::refused(
        "nsfw_opt_in_required",
        "previewing NSFW media requires include_nsfw/--include-nsfw",
    ))
}

/// Fetch a file row for preview rendering and map missing ids consistently.
pub fn require_file(db: &omera_storage::Database, file_id: i64) -> Result<ImageFile, CliError> {
    db.get_file_by_id(file_id)?
        .ok_or_else(|| CliError::not_found("file_not_found", format!("no file with id {file_id}")))
}

/// Render one bounded thumbnail. `format` controls the returned encoded bytes;
/// `max_edge` caps the longest side.
pub fn render_thumbnail(
    data_dir: &Path,
    file: &ImageFile,
    max_edge: u32,
    format: PreviewFormat,
) -> Result<RenderedImage, CliError> {
    let max_edge = validate_thumbnail_edge(max_edge)?;
    let image = load_downscaled_source(data_dir, file, max_edge)?;
    let rendered = encode_image(&image, format)?;
    ensure_output_cap(&rendered, MAX_THUMBNAIL_BYTES, "thumbnail")?;
    Ok(rendered)
}

/// Render up to 25 numbered thumbnails into one bounded contact-sheet image.
pub fn render_contact_sheet(
    data_dir: &Path,
    files: &[ImageFile],
    columns: usize,
    max_edge: u32,
    format: PreviewFormat,
) -> Result<ContactSheetImage, CliError> {
    if files.is_empty() {
        return Err(CliError::usage(
            "a contact sheet requires at least one file id",
        ));
    }
    if files.len() > MAX_CONTACT_SHEET_IMAGES {
        return Err(CliError::payload_too_large(format!(
            "contact sheets accept at most {MAX_CONTACT_SHEET_IMAGES} images per call"
        )));
    }
    let columns = validate_contact_sheet_columns(columns)?;
    let max_edge = validate_contact_sheet_edge(max_edge)?;

    let count = files.len();
    let effective_columns = columns.min(count);
    let rows = count.div_ceil(effective_columns);
    let margin = (max_edge / 128).clamp(4, 16);
    let gap = (max_edge / 256).clamp(2, 8);
    let available_width = max_edge - 2 * margin - (effective_columns as u32 - 1) * gap;
    let available_height = max_edge - 2 * margin - (rows as u32 - 1) * gap;
    let cell_size = (available_width / effective_columns as u32)
        .min(available_height / rows as u32)
        .max(1);
    let canvas_width =
        2 * margin + effective_columns as u32 * cell_size + (effective_columns as u32 - 1) * gap;
    let canvas_height = 2 * margin + rows as u32 * cell_size + (rows as u32 - 1) * gap;

    let mut canvas = RgbaImage::from_pixel(canvas_width, canvas_height, Rgba([18, 18, 18, 255]));
    let mut tiles = Vec::with_capacity(count);
    for (position, file) in files.iter().enumerate() {
        let column = position % effective_columns;
        let row = position / effective_columns;
        let x = margin + column as u32 * (cell_size + gap);
        let y = margin + row as u32 * (cell_size + gap);
        let tile = ContactSheetTile {
            index: position + 1,
            x,
            y,
            width: cell_size,
            height: cell_size,
        };
        draw_tile(&mut canvas, data_dir, file, &tile)?;
        tiles.push(tile);
    }

    let encoded = encode_image(&DynamicImage::ImageRgba8(canvas), format)?;
    ensure_output_cap(&encoded, MAX_CONTACT_SHEET_BYTES, "contact sheet")?;
    if encoded.width > max_edge || encoded.height > max_edge {
        return Err(CliError::domain(
            "preview_failed",
            "contact sheet exceeded its max-edge bound",
        ));
    }
    Ok(ContactSheetImage {
        image: encoded,
        columns: effective_columns,
        rows,
        cell_size,
        margin,
        gap,
        tiles,
    })
}

/// Write explicitly requested CLI preview output, refusing to overwrite any
/// source media file (or the active database file) involved in the request.
pub fn write_preview_output(
    out_path: &Path,
    rendered: &RenderedImage,
    protected_paths: &[&Path],
) -> Result<PathBuf, CliError> {
    if out_path.is_dir() {
        return Err(CliError::usage(format!(
            "preview output '{}' is a directory",
            out_path.display()
        )));
    }
    let out_absolute = absolute_path(out_path)?;
    for protected in protected_paths {
        if same_path(&out_absolute, &absolute_path(protected)?) {
            return Err(CliError::refused(
                "preview_output_conflict",
                format!(
                    "refusing to overwrite source media or database '{}'; choose a different --out path",
                    protected.display()
                ),
            ));
        }
    }
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|error| {
                CliError::domain(
                    "preview_failed",
                    format!(
                        "failed to create preview directory '{}': {error}",
                        parent.display()
                    ),
                )
            })?;
        }
    }
    fs::write(out_path, &rendered.bytes).map_err(|error| {
        CliError::domain(
            "preview_failed",
            format!("failed to write preview '{}': {error}", out_path.display()),
        )
    })?;
    Ok(out_absolute)
}

fn ensure_output_cap(rendered: &RenderedImage, cap: usize, kind: &str) -> Result<(), CliError> {
    if rendered.bytes.len() > cap {
        return Err(CliError::payload_too_large(format!(
            "{kind} output is {} bytes, above the {cap}-byte cap; lower max_edge or columns",
            rendered.bytes.len()
        )));
    }
    Ok(())
}

fn cache_path_for(data_dir: &Path, file: &ImageFile, max_edge: u32) -> PathBuf {
    data_dir.join("thumbnails").join(format!(
        "{}_{}_{}.webp",
        file.id.unwrap_or(0),
        file.modified_at,
        max_edge
    ))
}

fn cached_source_image(data_dir: &Path, file: &ImageFile, max_edge: u32) -> Option<DynamicImage> {
    let path = cache_path_for(data_dir, file, max_edge);
    if !path.is_file() {
        return None;
    }
    image::open(path).ok()
}

fn load_downscaled_source(
    data_dir: &Path,
    file: &ImageFile,
    max_edge: u32,
) -> Result<DynamicImage, CliError> {
    if let Some(cached) = cached_source_image(data_dir, file, max_edge) {
        if cached.width().max(cached.height()) <= max_edge {
            return Ok(cached);
        }
    }
    let source_path = Path::new(&file.path);
    if !source_path.is_file() {
        return Err(CliError::not_found(
            "source_missing",
            format!("source media file not found: {}", source_path.display()),
        ));
    }
    let decoded = image::open(source_path).map_err(|error| {
        CliError::domain(
            "preview_failed",
            format!("failed to decode '{}': {error}", source_path.display()),
        )
    })?;
    Ok(fit_within(decoded, max_edge, max_edge))
}

fn fit_within(image: DynamicImage, max_width: u32, max_height: u32) -> DynamicImage {
    let width = image.width();
    let height = image.height();
    if width == 0 || height == 0 || (width <= max_width && height <= max_height) {
        return image;
    }
    let width_ratio = max_width as f64 / width as f64;
    let height_ratio = max_height as f64 / height as f64;
    let ratio = width_ratio.min(height_ratio);
    let target_width = ((width as f64 * ratio).round() as u32).max(1);
    let target_height = ((height as f64 * ratio).round() as u32).max(1);
    image.resize_exact(target_width, target_height, FilterType::Lanczos3)
}

fn draw_tile(
    canvas: &mut RgbaImage,
    data_dir: &Path,
    file: &ImageFile,
    tile: &ContactSheetTile,
) -> Result<(), CliError> {
    let cell = tile.width.min(tile.height);
    fill_rect(
        canvas,
        tile.x,
        tile.y,
        tile.width,
        tile.height,
        Rgba([36, 36, 36, 255]),
    );

    let source = load_downscaled_source(data_dir, file, cell)?;
    let fitted = fit_within(source, cell, cell);
    let image_x = tile.x + (tile.width - fitted.width()) / 2;
    let image_y = tile.y + (tile.height - fitted.height()) / 2;
    let rgba = fitted.to_rgba8();
    image::imageops::overlay(canvas, &rgba, image_x as i64, image_y as i64);

    draw_number_badge(canvas, tile);
    Ok(())
}

fn fill_rect(canvas: &mut RgbaImage, x: u32, y: u32, width: u32, height: u32, color: Rgba<u8>) {
    let max_x = (x + width).min(canvas.width());
    let max_y = (y + height).min(canvas.height());
    for py in y..max_y {
        for px in x..max_x {
            canvas.put_pixel(px, py, color);
        }
    }
}

fn draw_number_badge(canvas: &mut RgbaImage, tile: &ContactSheetTile) {
    let scale = (tile.width / 96).clamp(1, 4);
    let digits: Vec<u8> = tile
        .index
        .to_string()
        .bytes()
        .map(|byte| byte.saturating_sub(b'0'))
        .collect();
    let glyph_width = 5 * scale;
    let glyph_height = 7 * scale;
    let digit_gap = scale;
    let padding = 2 * scale;
    let text_width =
        digits.len() as u32 * glyph_width + (digits.len().saturating_sub(1) as u32) * digit_gap;
    let badge_width = text_width + 2 * padding;
    let badge_height = glyph_height + 2 * padding;
    let badge_x = tile.x + padding;
    let badge_y = tile.y + padding;
    fill_rect(
        canvas,
        badge_x,
        badge_y,
        badge_width,
        badge_height,
        Rgba([10, 10, 10, 255]),
    );
    for (digit_index, digit) in digits.iter().enumerate() {
        let rows = digit_rows(*digit);
        let origin_x = badge_x + padding + digit_index as u32 * (glyph_width + digit_gap);
        let origin_y = badge_y + padding;
        for (row_index, row_bits) in rows.iter().enumerate() {
            for column in 0..5u32 {
                if row_bits & (1 << (4 - column)) != 0 {
                    fill_rect(
                        canvas,
                        origin_x + column * scale,
                        origin_y + row_index as u32 * scale,
                        scale,
                        scale,
                        Rgba([245, 245, 245, 255]),
                    );
                }
            }
        }
    }
}

fn digit_rows(digit: u8) -> [u8; 7] {
    const DIGITS: [[u8; 7]; 10] = [
        [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
    ];
    DIGITS.get(digit as usize).copied().unwrap_or([0; 7])
}

fn encode_image(image: &DynamicImage, format: PreviewFormat) -> Result<RenderedImage, CliError> {
    let mut bytes = Vec::new();
    match format {
        PreviewFormat::Png => {
            image
                .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
                .map_err(|error| {
                    CliError::domain("preview_failed", format!("failed to encode PNG: {error}"))
                })?;
        }
        PreviewFormat::Jpeg => {
            let rgb = image.to_rgb8();
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 82);
            encoder.encode_image(&rgb).map_err(|error| {
                CliError::domain("preview_failed", format!("failed to encode JPEG: {error}"))
            })?;
        }
        PreviewFormat::Webp => {
            image
                .write_to(&mut Cursor::new(&mut bytes), ImageFormat::WebP)
                .map_err(|error| {
                    CliError::domain("preview_failed", format!("failed to encode WebP: {error}"))
                })?;
        }
    }
    Ok(RenderedImage {
        bytes,
        width: image.width(),
        height: image.height(),
        format,
    })
}

fn absolute_path(path: &Path) -> Result<PathBuf, CliError> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .map_err(|error| CliError::domain("io_error", error.to_string()))
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}
