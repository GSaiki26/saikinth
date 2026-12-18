//! The server list icon of a local server, `server-icon.png` in the server
//! folder. Minecraft only shows it when it is a 64x64 PNG.
use super::{local_server_dir, read_server_file_bytes};
use crate::ErrorKind;
use crate::State;
use crate::util::fetch;
use crate::util::io::IOError;
use anyhow::{Context, bail};
use base64::Engine;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

const ICON_FILE_NAME: &str = "server-icon.png";

/// Side length of the icon Minecraft expects.
const ICON_SIZE: u32 = 64;

/// Largest picked image that is decoded.
const MAX_SOURCE_BYTES: u64 = 10 * 1024 * 1024;

/// Largest width or height of a picked image.
const MAX_SOURCE_DIMENSION: u32 = 8192;

/// Most memory one decode may allocate.
const MAX_DECODE_ALLOC_BYTES: u64 = 256 * 1024 * 1024;

/// Bounds how many picked images are decoded at once.
static ICON_DECODES: tokio::sync::Semaphore =
    tokio::sync::Semaphore::const_new(2);

/// The server icon as a `data:image/png;base64,…` URL, or `None` when the
/// server has none.
pub async fn get_icon(instance_id: &str) -> crate::Result<Option<String>> {
    let state = State::get().await?;
    let server_dir = local_server_dir(instance_id, &state).await?;
    Ok(read_server_file_bytes(server_dir, ICON_FILE_NAME)
        .await?
        .map(|bytes| png_data_url(&bytes)))
}

/// Turns the image at `path` into the server icon: it is cropped to a
/// centered square and scaled to 64x64. Returns the new icon as a data URL.
#[tracing::instrument(skip(path))]
pub async fn set_icon(instance_id: &str, path: &Path) -> crate::Result<String> {
    let state = State::get().await?;
    let server_dir = local_server_dir(instance_id, &state).await?;

    tracing::info!("setting local server icon...");
    let source = path.to_path_buf();
    let permit = ICON_DECODES.acquire().await?;
    let png = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        render_icon(&source)
    })
    .await?
    .inspect_err(|error| {
        tracing::warn!(
            error_kind = crate::error_code(error),
            %error,
            "setting local server icon failed."
        );
    })?;

    fetch::write_atomic(
        &server_dir.join(ICON_FILE_NAME),
        &png,
        &state.io_semaphore,
    )
    .await?;
    tracing::info!(bytes = png.len(), "local server icon set.");
    Ok(png_data_url(&png))
}

/// Deletes the server icon if there is one.
#[tracing::instrument]
pub async fn remove_icon(instance_id: &str) -> crate::Result<()> {
    let state = State::get().await?;
    let path: PathBuf = local_server_dir(instance_id, &state)
        .await?
        .join(ICON_FILE_NAME);
    tracing::info!("removing local server icon...");
    match tokio::fs::remove_file(&path).await {
        Ok(()) => {
            tracing::info!("local server icon removed.");
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(IOError::with_path(error, &path).into()),
    }
}

fn png_data_url(png: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

/// Reads, decodes and scales the picked image to the PNG bytes of a server
/// icon. Blocks; run it off the async runtime.
fn render_icon(path: &Path) -> crate::Result<Vec<u8>> {
    let file = std::fs::File::open(path)
        .map_err(|error| IOError::with_path(error, path))?;
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| IOError::with_path(error, path))?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        bail!(ErrorKind::InvalidImage(format!(
            "the image is larger than {MAX_SOURCE_BYTES} bytes"
        )));
    }

    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .context(ErrorKind::InvalidImage(
            "the image format could not be identified".to_string(),
        ))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_DIMENSION);
    limits.max_image_height = Some(MAX_SOURCE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    reader.limits(limits);
    let image = reader.decode().context(ErrorKind::InvalidImage(
        "the image could not be decoded".to_string(),
    ))?;
    if image.width() == 0 || image.height() == 0 {
        bail!(ErrorKind::InvalidImage("the image is empty".to_string()));
    }

    let mut png = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(square_icon(&image).to_rgba8())
        .write_to(&mut png, ImageFormat::Png)
        .context(ErrorKind::InvalidImage(
            "the icon could not be encoded as PNG".to_string(),
        ))?;
    Ok(png.into_inner())
}

/// Crops the image to a centered square and scales it to [`ICON_SIZE`].
fn square_icon(image: &DynamicImage) -> DynamicImage {
    let side = image.width().min(image.height());
    image
        .crop_imm(
            (image.width() - side) / 2,
            (image.height() - side) / 2,
            side,
            side,
        )
        .resize_exact(ICON_SIZE, ICON_SIZE, FilterType::Lanczos3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GenericImageView, Rgba, RgbaImage};

    fn write_image(dir: &Path, name: &str, image: &RgbaImage) -> PathBuf {
        let path = dir.join(name);
        image.save(&path).unwrap();
        path
    }

    fn decode(png: &[u8]) -> DynamicImage {
        image::load_from_memory_with_format(png, ImageFormat::Png).unwrap()
    }

    #[test]
    fn icons_are_center_cropped_to_64x64_png() {
        let dir = tempfile::tempdir().unwrap();
        let red = Rgba([255, 0, 0, 255]);
        let blue = Rgba([0, 0, 255, 255]);
        let wide = RgbaImage::from_fn(300, 100, |x, _| {
            if (100..200).contains(&x) { blue } else { red }
        });
        let png =
            render_icon(&write_image(dir.path(), "wide.png", &wide)).unwrap();
        let icon = decode(&png);
        assert_eq!(icon.dimensions(), (ICON_SIZE, ICON_SIZE));
        for (x, y) in [(0, 0), (32, 32), (63, 63), (0, 63), (63, 0)] {
            let pixel = icon.get_pixel(x, y);
            assert!(pixel[2] > 200 && pixel[0] < 50, "{x},{y}: {pixel:?}");
        }

        let tall = RgbaImage::from_fn(10, 40, |_, y| {
            if (15..25).contains(&y) { blue } else { red }
        });
        let icon = decode(
            &render_icon(&write_image(dir.path(), "tall.png", &tall)).unwrap(),
        );
        assert_eq!(icon.dimensions(), (ICON_SIZE, ICON_SIZE));
        assert!(icon.get_pixel(32, 32)[2] > 200);
    }

    #[test]
    fn other_formats_are_converted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("picture.bin");
        DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            8,
            8,
            image::Rgb([0, 255, 0]),
        ))
        .save_with_format(&path, ImageFormat::Jpeg)
        .unwrap();
        let png = render_icon(&path).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(decode(&png).dimensions(), (ICON_SIZE, ICON_SIZE));
    }

    #[test]
    fn invalid_images_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let garbage = dir.path().join("garbage.png");
        std::fs::write(&garbage, b"definitely not an image").unwrap();
        assert_eq!(
            crate::error_code(&render_icon(&garbage).unwrap_err()),
            "invalid_image"
        );

        let truncated = dir.path().join("truncated.png");
        let mut bytes = std::fs::read(write_image(
            dir.path(),
            "whole.png",
            &RgbaImage::new(32, 32),
        ))
        .unwrap();
        bytes.truncate(bytes.len() / 2);
        std::fs::write(&truncated, bytes).unwrap();
        assert_eq!(
            crate::error_code(&render_icon(&truncated).unwrap_err()),
            "invalid_image"
        );

        let oversized = dir.path().join("oversized.png");
        std::fs::write(&oversized, vec![0u8; MAX_SOURCE_BYTES as usize + 1])
            .unwrap();
        assert_eq!(
            crate::error_code(&render_icon(&oversized).unwrap_err()),
            "invalid_image"
        );

        let too_wide = write_image(
            dir.path(),
            "too-wide.png",
            &RgbaImage::new(MAX_SOURCE_DIMENSION + 1, 1),
        );
        assert_eq!(
            crate::error_code(&render_icon(&too_wide).unwrap_err()),
            "invalid_image"
        );

        assert!(render_icon(&dir.path().join("missing.png")).is_err());
    }

    #[test]
    fn data_urls_carry_the_png() {
        let png = b"\x89PNG\r\n\x1a\nrest";
        let url = png_data_url(png);
        let encoded = url.strip_prefix("data:image/png;base64,").unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .unwrap(),
            png
        );
    }

    #[tokio::test]
    async fn icon_files_are_read_as_raw_bytes() {
        let server = tempfile::tempdir().unwrap();
        assert_eq!(
            read_server_file_bytes(server.path().to_path_buf(), ICON_FILE_NAME)
                .await
                .unwrap(),
            None
        );
        let bytes = vec![0x89, 0xff, 0x00, 0xfe];
        std::fs::write(server.path().join(ICON_FILE_NAME), &bytes).unwrap();
        assert_eq!(
            read_server_file_bytes(server.path().to_path_buf(), ICON_FILE_NAME)
                .await
                .unwrap(),
            Some(bytes)
        );
    }
}
