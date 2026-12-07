//! Image manipulation: independent copies, pixel access, and encoded output.
//!
//! The producing operations return a new [`Image`] and leave their source unchanged. Results keep the decode limits:
//! 16384 pixels per axis and 25 million pixels. A failed call leaves the source and its outputs untouched.

use super::{Context, Image, ImageInfo};
use crate::error::{Error, Result, Status, check, cleanup};
use crate::style::Color;
use crate::sys;
use std::slice;

/// Pixel channels for [`Image::copy_pixels`] and [`Image::update_pixels`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PixelFormat {
    #[default]
    Rgba8,
    Bgra8,
}

impl PixelFormat {
    pub(crate) const fn raw(self) -> u32 {
        match self {
            Self::Rgba8 => sys::OT_IMAGE_RGBA8,
            Self::Bgra8 => sys::OT_IMAGE_BGRA8,
        }
    }
}

/// Alpha handling for [`Image::update_pixels`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PixelAlpha {
    /// Keep the alpha channel.
    #[default]
    Straight,
    /// Force every pixel opaque.
    Opaque,
}

impl PixelAlpha {
    pub(crate) const fn raw(self) -> u32 {
        match self {
            Self::Straight => sys::OT_IMAGE_ALPHA_STRAIGHT,
            Self::Opaque => sys::OT_IMAGE_ALPHA_OPAQUE,
        }
    }
}

/// The resampling filter of [`Image::resize`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageFilter {
    /// Box for shrinking and triangle for enlarging.
    #[default]
    Default,
    Area,
    Triangle,
    CubicBSpline,
    CatmullRom,
    Mitchell,
    Nearest,
}

impl ImageFilter {
    pub(crate) const fn raw(self) -> u32 {
        match self {
            Self::Default => sys::OT_IMAGE_FILTER_DEFAULT,
            Self::Area => sys::OT_IMAGE_FILTER_AREA,
            Self::Triangle => sys::OT_IMAGE_FILTER_TRIANGLE,
            Self::CubicBSpline => sys::OT_IMAGE_FILTER_CUBIC_BSPLINE,
            Self::CatmullRom => sys::OT_IMAGE_FILTER_CATMULL_ROM,
            Self::Mitchell => sys::OT_IMAGE_FILTER_MITCHELL,
            Self::Nearest => sys::OT_IMAGE_FILTER_NEAREST,
        }
    }
}

/// A lossless rotation or mirror for [`Image::transform`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageTransform {
    Rotate90,
    Rotate180,
    Rotate270,
    /// Mirror top to bottom.
    Flip,
    /// Mirror left to right.
    Flop,
}

impl ImageTransform {
    pub(crate) const fn raw(self) -> u32 {
        match self {
            Self::Rotate90 => sys::OT_IMAGE_ROTATE_90,
            Self::Rotate180 => sys::OT_IMAGE_ROTATE_180,
            Self::Rotate270 => sys::OT_IMAGE_ROTATE_270,
            Self::Flip => sys::OT_IMAGE_FLIP,
            Self::Flop => sys::OT_IMAGE_FLOP,
        }
    }
}

/// How [`Image::composite`] combines an overlay with its base.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageBlend {
    /// The overlay over the base, blended in linear light; the output keeps straight alpha.
    #[default]
    SourceOver,
    /// The overlay replaces the base's color, keeping the opacity-scaled overlay alpha.
    Source,
    /// The base over the overlay.
    DestinationOver,
}

impl ImageBlend {
    pub(crate) const fn raw(self) -> u32 {
        match self {
            Self::SourceOver => sys::OT_IMAGE_BLEND_SOURCE_OVER,
            Self::Source => sys::OT_IMAGE_BLEND_SOURCE,
            Self::DestinationOver => sys::OT_IMAGE_BLEND_DESTINATION_OVER,
        }
    }
}

/// The container format an image was decoded from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// A format this crate does not name, from a newer native library.
    #[default]
    Unknown,
    Png,
    /// Straight-alpha RGBA8 pixels, from [`Image::from_rgba`].
    Rgba,
    Jpeg,
    Webp,
    Gif,
}

impl ImageFormat {
    pub(crate) const fn from_raw(raw: u32) -> Self {
        match raw {
            sys::OT_IMAGE_FORMAT_PNG => Self::Png,
            sys::OT_IMAGE_FORMAT_RGBA => Self::Rgba,
            sys::OT_IMAGE_FORMAT_JPEG => Self::Jpeg,
            sys::OT_IMAGE_FORMAT_WEBP => Self::Webp,
            sys::OT_IMAGE_FORMAT_GIF => Self::Gif,
            _ => Self::Unknown,
        }
    }
}

/// Whether an encoded image's color space was declared or assumed to be sRGB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageColorStatus {
    /// No profile says otherwise; native code treats the pixels as sRGB.
    #[default]
    AssumedSrgb,
    /// The data carries an explicit sRGB profile.
    ExplicitSrgb,
}

impl ImageColorStatus {
    pub(crate) const fn from_raw(raw: u32) -> Self {
        match raw {
            sys::OT_IMAGE_EXPLICIT_SRGB => Self::ExplicitSrgb,
            _ => Self::AssumedSrgb,
        }
    }
}

/// The metadata [`Image::inspect`] reports. The same record as [`Image::info`].
pub type ImageDescription = ImageInfo;

/// A leased, writable view of an image's straight sRGB RGBA8 pixels, from [`Image::take_pixels`].
///
/// Taking the pixels consumes the image's exclusivity: the [`Image`] it came from, and every alias of it, goes stale,
/// and only releasing the lease by dropping this value makes the storage usable again. A lease holds its Context open
/// and counts against the Context's lease and lease-byte limits.
pub struct ImagePixels {
    context: Context,
    lease: sys::ot_handle,
    pixels: u64,
    byte_count: usize,
}

impl std::fmt::Debug for ImagePixels {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("ImagePixels").field("byte_count", &self.byte_count).finish_non_exhaustive()
    }
}

impl ImagePixels {
    /// The pixels, `height` tight rows of `width * 4` bytes.
    pub fn pixels(&self) -> &[u8] {
        // SAFETY: native code lends `byte_count` bytes until the lease is released, and this owner holds the lease.
        unsafe { slice::from_raw_parts(self.pixels as usize as *const u8, self.byte_count) }
    }

    /// The pixels, writable in place.
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        // SAFETY: as `pixels`, and `&mut self` excludes the shared borrow.
        unsafe { slice::from_raw_parts_mut(self.pixels as usize as *mut u8, self.byte_count) }
    }

    /// The byte count, `width * height * 4`.
    pub fn len(&self) -> usize {
        self.byte_count
    }

    pub fn is_empty(&self) -> bool {
        self.byte_count == 0
    }
}

impl Drop for ImagePixels {
    fn drop(&mut self) {
        cleanup("ot_image_pixels_release", unsafe { sys::ot_image_pixels_release(self.context.as_raw(), &self.lease) });
    }
}

/// The tight byte count of `width` by `height` RGBA8 pixels, or [`Status::InvalidArgument`] when it does not fit.
fn pixel_bytes(width: u32, height: u32) -> Result<u64> {
    u64::from(width)
        .checked_mul(4)
        .and_then(|row| row.checked_mul(u64::from(height)))
        .ok_or(Error::Native { operation: "ot_image_copy_pixels", status: Status::InvalidArgument })
}

impl Image {
    /// A second handle that shares the immutable storage of this image. Each handle releases on its own.
    ///
    /// Writing pixels with [`Self::update_pixels`] fails with [`Status::ImageBusy`] while any retained handle exists.
    pub fn retain(&self) -> Result<Self> {
        let handle = self.handle();
        Self::create(self.context(), "ot_image_retain", |context, out| unsafe {
            sys::ot_image_retain(context, &handle, out)
        })
    }

    /// A copy of the pixels and encoded data in `destination`, for a Context that cannot share this image's storage.
    pub fn clone_into(&self, destination: &Context) -> Result<Self> {
        let (source, handle) = self.raw();
        Self::create(destination, "ot_image_clone", |context, out| unsafe {
            sys::ot_image_clone(context, source, handle, out)
        })
    }

    /// A resized copy. Both sides are at least 1.
    pub fn resize(&self, width: u32, height: u32, filter: ImageFilter) -> Result<Self> {
        let handle = self.handle();
        Self::create(self.context(), "ot_image_resize", |context, out| unsafe {
            sys::ot_image_resize(context, &handle, width, height, filter.raw(), out)
        })
    }

    /// A copy of the region at `(left, top)` of `width` by `height`, which must lie inside the source and be nonempty.
    pub fn extract(&self, left: u32, top: u32, width: u32, height: u32) -> Result<Self> {
        let handle = self.handle();
        Self::create(self.context(), "ot_image_extract", |context, out| unsafe {
            sys::ot_image_extract(context, &handle, left, top, width, height, out)
        })
    }

    /// A copy with `top`, `right`, `bottom`, and `left` pixels of `background` added around it. All zero copies, and a
    /// side sum past `u32` is rejected.
    pub fn extend(&self, top: u32, right: u32, bottom: u32, left: u32, background: Color) -> Result<Self> {
        let handle = self.handle();
        let rgba = [background.r, background.g, background.b, background.a];
        Self::create(self.context(), "ot_image_extend", |context, out| unsafe {
            sys::ot_image_extend(context, &handle, top, right, bottom, left, rgba.as_ptr(), out)
        })
    }

    /// A rotated or mirrored copy.
    pub fn transform(&self, operation: ImageTransform) -> Result<Self> {
        let handle = self.handle();
        Self::create(self.context(), "ot_image_transform", |context, out| unsafe {
            sys::ot_image_transform(context, &handle, operation.raw(), out)
        })
    }

    /// A copy of this image with `overlay` blended in at `(left, top)`, clipped to both images. Both images and the
    /// result belong to this image's Context. `opacity` is 0 to 255.
    pub fn composite(&self, overlay: &Image, left: i32, top: i32, blend: ImageBlend, opacity: u8) -> Result<Self> {
        let (base, overlay) = (self.handle(), overlay.handle());
        Self::create(self.context(), "ot_image_composite", |context, out| unsafe {
            sys::ot_image_composite(context, &base, &overlay, left, top, blend.raw(), opacity, out)
        })
    }

    /// Copies the pixels as `height` tight rows of `width * 4` bytes in `format`.
    pub fn copy_pixels(&self, format: PixelFormat) -> Result<Vec<u8>> {
        const OPERATION: &str = "ot_image_copy_pixels";
        let info = self.info()?;
        let stride =
            info.width.checked_mul(4).ok_or(Error::Native { operation: OPERATION, status: Status::InvalidArgument })?;
        let length = pixel_bytes(info.width, info.height)?;
        let capacity = usize::try_from(length)
            .map_err(|_| Error::Native { operation: OPERATION, status: Status::InvalidArgument })?;
        let mut pixels = vec![0; capacity];
        let (context, handle) = self.raw();
        check(OPERATION, unsafe {
            sys::ot_image_copy_pixels(context, handle, pixels.as_mut_ptr(), length, stride, format.raw())
        })?;
        Ok(pixels)
    }

    /// The image as PNG bytes. The encoding is cached on the image afterwards.
    pub fn png(&self) -> Result<Vec<u8>> {
        const OPERATION: &str = "ot_image_copy_png";
        let (context, handle) = self.raw();
        // A zero capacity reports the exact byte count and encodes the image.
        let mut length = 0;
        check(OPERATION, unsafe { sys::ot_image_copy_png(context, handle, std::ptr::null_mut(), 0, &mut length) })?;
        let capacity = usize::try_from(length)
            .map_err(|_| Error::Native { operation: OPERATION, status: Status::InvalidArgument })?;
        let mut bytes = vec![0; capacity];
        check(OPERATION, unsafe { sys::ot_image_copy_png(context, handle, bytes.as_mut_ptr(), length, &mut length) })?;
        bytes.truncate(usize::try_from(length).unwrap_or(capacity));
        Ok(bytes)
    }

    /// Leases the pixels for writing. It requires exclusive storage, so it fails with [`Status::ImageBusy`] while
    /// another handle was [retained](Self::retain).
    ///
    /// The image handle and every alias go stale until the lease is dropped, and no image operation accepts it.
    pub fn take_pixels(&self) -> Result<ImagePixels> {
        let mut raw = sys::ot_image_pixels::default();
        let (context, handle) = self.raw();
        check("ot_image_take_pixels", unsafe { sys::ot_image_take_pixels(context, handle, &mut raw) })?;
        self.transfer();
        let byte_count = match usize::try_from(raw.byte_count) {
            Ok(byte_count) => byte_count,
            // A lease blocks Context destruction, so one the host cannot address is released again.
            Err(_) => {
                cleanup("ot_image_pixels_release", unsafe { sys::ot_image_pixels_release(context, &raw.lease) });
                return Err(Error::Native { operation: "ot_image_take_pixels", status: Status::InvalidArgument });
            }
        };
        Ok(ImagePixels { context: self.context().clone(), lease: raw.lease, pixels: raw.pixels, byte_count })
    }

    /// Replaces the pixels of an image made by [`Image::from_rgba`], as `height` tight rows of `width * 4` bytes.
    ///
    /// The image must hold RGBA8 pixels of the same size, and cannot be retained by another handle.
    pub fn update_pixels(&self, pixels: &[u8], format: PixelFormat, alpha: PixelAlpha) -> Result<()> {
        const OPERATION: &str = "ot_image_update_pixels";
        let info = self.info()?;
        let stride =
            info.width.checked_mul(4).ok_or(Error::Native { operation: OPERATION, status: Status::InvalidArgument })?;
        let byte_count = u64::try_from(pixels.len())
            .map_err(|_| Error::Native { operation: OPERATION, status: Status::InvalidArgument })?;
        let (context, handle) = self.raw();
        check(OPERATION, unsafe {
            sys::ot_image_update_pixels(context, handle, pixels.as_ptr(), byte_count, stride, format.raw(), alpha.raw())
        })
    }

    /// The metadata that encoded PNG, JPEG, WebP, or GIF bytes describe, without returning an image. The bytes get the
    /// same format and size limits as [`Self::decode`].
    pub fn inspect(context: &Context, bytes: &[u8]) -> Result<ImageDescription> {
        let mut raw = sys::ot_image_info::default();
        check("ot_image_inspect", unsafe {
            sys::ot_image_inspect(context.as_raw(), bytes.as_ptr(), bytes.len() as u64, &mut raw)
        })?;
        Ok(ImageInfo::from_raw(&raw))
    }
}
