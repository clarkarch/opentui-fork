//! Image manipulation: copies, pixel access, encoded output, and the limits around them.

use opentui::native::{
    Context, ContextOptions, Image, ImageBlend, ImageColorStatus, ImageFilter, ImageFormat, ImageTransform, PixelAlpha,
    PixelFormat,
};
use opentui::{Result, Status};

/// A context with room for the images plus their copies.
fn context() -> Context {
    Context::new(ContextOptions { object_capacity: 32, render_cells_max: 1 }).expect("a context")
}

/// Straight-alpha RGBA pixels for a `width` by `height` image, filled with `pixel` repeated.
fn pixels(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
    pixel.repeat((width * height) as usize)
}

fn image(context: &Context, width: u32, height: u32, pixel: [u8; 4]) -> Image {
    Image::from_rgba(context, width, height, &pixels(width, height, pixel)).expect("an image")
}

fn status<T: std::fmt::Debug>(result: Result<T>) -> Status {
    result.expect_err("a native error").status().expect("a native status")
}

#[test]
fn copies_change_geometry_and_keep_the_source() -> Result<()> {
    let context = context();
    let source = image(&context, 4, 2, [10, 20, 30, 255]);
    assert_eq!(source.resize(2, 2, ImageFilter::Nearest)?.info()?.width, 2);
    assert_eq!(source.resize(8, 4, ImageFilter::CatmullRom)?.info()?.height, 4);
    assert_eq!(source.extract(1, 0, 2, 1)?.info()?.width, 2);
    let extended = source.extend(1, 2, 3, 4, opentui::style::Color::rgba(1, 2, 3, 4))?;
    let extended_info = extended.info()?;
    assert_eq!((extended_info.width, extended_info.height), (10, 6));
    assert!(extended_info.has_alpha);
    assert_eq!(source.transform(ImageTransform::Rotate90)?.info()?.width, 2);
    assert_eq!(source.transform(ImageTransform::Flop)?.info()?.height, 2);
    assert_eq!(source.info()?.width, 4);
    // Rejected geometry leaves the source count and pixels alone.
    assert_eq!(status(source.resize(0, 2, ImageFilter::Area)), Status::InvalidArgument);
    assert_eq!(status(source.extract(3, 0, 2, 1)), Status::InvalidArgument);
    assert_eq!(source.copy_pixels(PixelFormat::Rgba8)?, pixels(4, 2, [10, 20, 30, 255]));
    Ok(())
}

#[test]
fn composite_clips_and_honours_blend_and_opacity() -> Result<()> {
    let context = context();
    let base = image(&context, 4, 4, [0, 0, 0, 255]);
    let overlay = image(&context, 2, 2, [200, 100, 50, 255]);
    // Negative positions clip the overlay, and the result keeps the base size.
    let composed = base.composite(&overlay, -1, -1, ImageBlend::Source, 128)?;
    assert_eq!((composed.info()?.width, composed.info()?.height), (4, 4));
    let out = composed.copy_pixels(PixelFormat::Rgba8)?;
    assert_eq!(&out[..4], &[200, 100, 50, 128]);
    // Source over black at half opacity blends.
    let over = base.composite(&overlay, 0, 0, ImageBlend::SourceOver, 128)?.copy_pixels(PixelFormat::Rgba8)?;
    let pixel = &over[..3];
    assert!(pixel.iter().all(|&channel| channel > 0), "{pixel:?}");
    // A fully transparent pass leaves the base.
    let clear = base.composite(&overlay, 0, 0, ImageBlend::DestinationOver, 0)?.copy_pixels(PixelFormat::Rgba8)?;
    assert_eq!(&clear[..4], &[0, 0, 0, 255]);
    Ok(())
}

#[test]
fn pixels_come_out_in_either_channel_order() -> Result<()> {
    let context = context();
    let source = image(&context, 1, 1, [1, 2, 3, 4]);
    assert_eq!(source.copy_pixels(PixelFormat::Rgba8)?, [1, 2, 3, 4]);
    assert_eq!(source.copy_pixels(PixelFormat::Bgra8)?, [3, 2, 1, 4]);
    Ok(())
}

#[test]
fn a_png_round_trips_through_inspect_and_decode() -> Result<()> {
    let context = context();
    let source = image(&context, 3, 2, [7, 8, 9, 255]);
    let png = source.png()?;
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    // The encoding is cached, so a second copy is identical.
    assert_eq!(&source.png()?, &png);
    let described = Image::inspect(&context, &png)?;
    assert_eq!((described.format, described.width, described.height), (ImageFormat::Png, 3, 2));
    assert_eq!(described.color_status, ImageColorStatus::AssumedSrgb);
    let decoded = Image::decode(&context, &png)?;
    assert_eq!(decoded.info()?.format, ImageFormat::Png);
    assert_eq!(decoded.copy_pixels(PixelFormat::Rgba8)?, pixels(3, 2, [7, 8, 9, 255]));
    assert_eq!(status(Image::inspect(&context, b"not an image")), Status::ImageUnsupportedFormat);
    Ok(())
}

#[test]
fn update_pixels_rewrites_a_pixel_image_in_place() -> Result<()> {
    let context = context();
    let source = image(&context, 2, 1, [0, 0, 0, 255]);
    source.update_pixels(&[9, 8, 7, 0, 5, 4, 3, 0], PixelFormat::Rgba8, PixelAlpha::Opaque)?;
    // Opaque alpha replaces the incoming zero.
    assert_eq!(source.copy_pixels(PixelFormat::Rgba8)?, [9, 8, 7, 255, 5, 4, 3, 255]);
    // BGRA swaps the channels, and straight alpha keeps the fourth byte.
    source.update_pixels(&[1, 2, 3, 4, 5, 6, 7, 8], PixelFormat::Bgra8, PixelAlpha::Straight)?;
    assert_eq!(source.copy_pixels(PixelFormat::Rgba8)?, [3, 2, 1, 4, 7, 6, 5, 8]);
    assert_eq!(
        status(source.update_pixels(&[0; 4], PixelFormat::Rgba8, PixelAlpha::Straight)),
        Status::InvalidArgument
    );
    // A retained handle leaves the storage shared, so an update is rejected.
    let _retained = source.retain()?;
    assert_eq!(status(source.update_pixels(&[0; 8], PixelFormat::Rgba8, PixelAlpha::Straight)), Status::ImageBusy);
    Ok(())
}

#[test]
fn a_pixel_lease_aliases_the_storage_and_staleness_ends_with_it() {
    let context = context();
    let source = image(&context, 2, 2, [1, 1, 1, 255]);
    // A retained handle keeps the storage shared, so the lease is refused.
    let retained = source.retain().expect("a retained handle");
    assert_eq!(source.take_pixels().expect_err("a retained handle is busy").status(), Some(Status::ImageBusy));
    drop(retained);
    let mut lease = source.take_pixels().expect("an exclusive lease");
    assert_eq!(lease.len(), 16);
    lease.pixels_mut()[0..4].copy_from_slice(&[5, 6, 7, 255]);
    assert_eq!(&lease.pixels()[..4], &[5, 6, 7, 255]);
    // Taking the pixels staled the image handle, and dropping the image owner is not a destroy of the lease.
    assert_eq!(source.info().expect_err("a stale handle").status(), Some(Status::StaleHandle));
    drop(source);
    assert_eq!(lease.pixels().len(), 16);
    // Releasing the lease leaves the context usable.
    drop(lease);
    let other = image(&context, 1, 1, [0, 0, 0, 255]);
    assert_eq!(other.info().expect("the context still works").width, 1);
}

#[test]
fn retain_and_clone_into_produce_independent_handles() -> Result<()> {
    let first = context();
    let other = context();
    let source = image(&first, 1, 1, [1, 2, 3, 255]);
    let retained = source.retain()?;
    assert_eq!(retained.copy_pixels(PixelFormat::Rgba8)?, [1, 2, 3, 255]);
    // A clone lands in the destination context and owns its own pixels.
    let cloned = source.clone_into(&other)?;
    cloned.update_pixels(&[4, 5, 6, 255], PixelFormat::Rgba8, PixelAlpha::Straight)?;
    assert_eq!(cloned.copy_pixels(PixelFormat::Rgba8)?, [4, 5, 6, 255]);
    assert_eq!(source.copy_pixels(PixelFormat::Rgba8)?, [1, 2, 3, 255]);
    assert_eq!(retained.copy_pixels(PixelFormat::Rgba8)?, [1, 2, 3, 255]);
    Ok(())
}

#[test]
fn info_reports_format_dimensions_and_orientation() -> Result<()> {
    let context = context();
    let source = image(&context, 2, 3, [1, 2, 3, 255]);
    let info = source.info()?;
    assert_eq!((info.width, info.height, info.source_width, info.source_height), (2, 3, 2, 3));
    assert_eq!((info.format, info.orientation, info.has_alpha), (ImageFormat::Rgba, 1, false));
    assert!(Image::from_rgba(&context, 1, 1, &[1, 2, 3, 4])?.info()?.has_alpha);
    assert_eq!(status(Image::from_rgba(&context, 2, 2, &[0; 15])), Status::InvalidArgument);
    Ok(())
}
