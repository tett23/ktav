//! Render the installed Apple Color Emoji face without Core Text fallback.

use super::{Image, Target, render_failed};
use crate::Result;
use core_foundation::array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef};
use core_foundation::attributed_string::{
    CFAttributedString, CFAttributedStringCreate, CFAttributedStringRef,
};
use core_foundation::base::{CFIndex, CFRange, CFType, CFTypeRef, TCFType};
use core_foundation::dictionary::{CFDictionary, CFDictionaryGetValue, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::url::CFURL;
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::{NonNull, null};

pub(super) const POSTSCRIPT_NAME: &str = "AppleColorEmoji";

const PREMULTIPLIED_LAST: u32 = 1;
const BYTE_ORDER_32_BIG: u32 = 4 << 12;

#[repr(C)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
struct Size {
    width: f64,
    height: f64,
}

#[repr(C)]
struct Rect {
    origin: Point,
    size: Size,
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontAttributeName: CFStringRef;
    static kCTFontURLAttribute: CFStringRef;

    fn CTFontCreateWithName(name: CFStringRef, size: f64, matrix: *const c_void) -> CFTypeRef;
    fn CTFontCopyPostScriptName(font: CFTypeRef) -> CFStringRef;
    fn CTFontCopyAttribute(font: CFTypeRef, attribute: CFStringRef) -> CFTypeRef;
    fn CTLineCreateWithAttributedString(text: CFAttributedStringRef) -> CFTypeRef;
    fn CTLineGetGlyphRuns(line: CFTypeRef) -> CFArrayRef;
    fn CTRunGetAttributes(run: CFTypeRef) -> CFDictionaryRef;
    fn CTRunGetGlyphCount(run: CFTypeRef) -> CFIndex;
    fn CTRunGetGlyphs(run: CFTypeRef, range: CFRange, output: *mut u16);
    fn CTLineGetImageBounds(line: CFTypeRef, context: *mut c_void) -> Rect;
    fn CTLineDraw(line: CFTypeRef, context: *mut c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: CFStringRef;

    fn CGColorSpaceCreateWithName(name: CFStringRef) -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *mut c_void,
        bitmap_info: u32,
    ) -> *mut c_void;
    fn CGContextSetTextPosition(context: *mut c_void, x: f64, y: f64);
    fn CGContextRelease(context: *mut c_void);
}

struct SystemFont {
    font: CFType,
    path: PathBuf,
}

impl SystemFont {
    fn resolve(path: &Path, ppem: u16) -> Option<Self> {
        let path = fs::canonicalize(path).ok()?;
        if !crate::system::is_macos_bundled(&path) {
            return None;
        }
        let name = CFString::new(POSTSCRIPT_NAME);
        // The scale is in points, and the null matrix preserves Core Text's default transform.
        let font =
            unsafe { CTFontCreateWithName(name.as_concrete_TypeRef(), f64::from(ppem), null()) };
        if font.is_null() {
            return None;
        }
        let font = unsafe { CFType::wrap_under_create_rule(font) };
        if !same_face(font.as_CFTypeRef(), &path) {
            return None;
        }
        Some(Self { font, path })
    }
}

fn same_face(font: CFTypeRef, path: &Path) -> bool {
    // The caller holds a CTFont from CTFontCreateWithName or a live CTLine.
    let name = unsafe { CTFontCopyPostScriptName(font) };
    if name.is_null()
        || unsafe { CFString::wrap_under_create_rule(name) } != CFString::new(POSTSCRIPT_NAME)
    {
        return false;
    }
    let url = unsafe { CTFontCopyAttribute(font, kCTFontURLAttribute) };
    if url.is_null() {
        return false;
    }
    unsafe { CFType::wrap_under_create_rule(url) }
        .downcast_into::<CFURL>()
        .and_then(|url| url.to_path())
        .and_then(|path| fs::canonicalize(path).ok())
        .is_some_and(|font_path| font_path == path)
}

pub(super) fn available(path: &Path) -> bool {
    SystemFont::resolve(path, 64).is_some()
}

pub(super) fn render(target: &Target, path: Option<&Path>, text: &str, ppem: u16) -> Result<Image> {
    let resolved = path
        .filter(|_| target.face.unwrap_or(0) == 0)
        .filter(|_| {
            crate::font_data::Face::from_index(&target.bytes, 0)
                .ok()
                .and_then(|face| face.name().ok())
                .and_then(|names| crate::sfnt::name(&names, crate::sfnt::POSTSCRIPT_NAME))
                .as_deref()
                == Some(POSTSCRIPT_NAME)
        })
        .and_then(|path| SystemFont::resolve(path, ppem))
        .ok_or_else(|| {
            render_failed("Core Text requires the installed Apple Color Emoji face 0")
        })?;
    let line = make_line(&resolved.font, text)?;
    check_runs(&line, &resolved)?;
    draw(&line)
}

fn make_line(font: &CFType, text: &str) -> Result<CFType> {
    // kCTFontAttributeName is a static CFString, and CFDictionary retains its values.
    let key = unsafe { CFString::wrap_under_get_rule(kCTFontAttributeName) };
    let attributes = CFDictionary::from_CFType_pairs(&[(key, font.clone())]);
    let text = CFString::new(text);
    let attributed = unsafe {
        CFAttributedStringCreate(
            null(),
            text.as_concrete_TypeRef(),
            attributes.as_concrete_TypeRef(),
        )
    };
    if attributed.is_null() {
        return Err(render_failed("could not create attributed text"));
    }
    let attributed = unsafe { CFAttributedString::wrap_under_create_rule(attributed) };
    let line = unsafe { CTLineCreateWithAttributedString(attributed.as_concrete_TypeRef()) };
    if line.is_null() {
        return Err(render_failed("could not create a Core Text line"));
    }
    Ok(unsafe { CFType::wrap_under_create_rule(line) })
}

fn check_runs(line: &CFType, resolved: &SystemFont) -> Result<()> {
    // The line owns the returned array and its runs. Each run owns its attributes.
    let runs = unsafe { CTLineGetGlyphRuns(line.as_CFTypeRef()) };
    if runs.is_null() {
        return Err(render_failed("Core Text produced no glyph runs"));
    }
    let count = unsafe { CFArrayGetCount(runs) };
    if count == 0 {
        return Err(render_failed("Core Text produced no glyph runs"));
    }
    for index in 0..count {
        let run = unsafe { CFArrayGetValueAtIndex(runs, index) };
        let attributes = unsafe { CTRunGetAttributes(run) };
        let font = unsafe { CFDictionaryGetValue(attributes, kCTFontAttributeName.cast()) };
        if font.is_null()
            || (font != resolved.font.as_CFTypeRef() && !same_face(font, &resolved.path))
        {
            return Err(render_failed("Core Text substituted a different font"));
        }
        let count = unsafe { CTRunGetGlyphCount(run) } as usize;
        let mut glyphs = vec![0; count];
        if count != 0 {
            // The zero-length range starting at 0 requests the entire run.
            unsafe {
                CTRunGetGlyphs(
                    run,
                    CFRange {
                        location: 0,
                        length: 0,
                    },
                    glyphs.as_mut_ptr(),
                )
            };
        }
        if glyphs.contains(&0) {
            return Err(render_failed("Core Text produced a .notdef glyph"));
        }
    }
    Ok(())
}

struct BitmapContext(NonNull<c_void>);

impl Drop for BitmapContext {
    fn drop(&mut self) {
        unsafe { CGContextRelease(self.0.as_ptr()) };
    }
}

fn draw(line: &CFType) -> Result<Image> {
    let line = line.as_CFTypeRef();
    // A null context asks for the bounds relative to a baseline at the origin.
    let bounds = unsafe { CTLineGetImageBounds(line, std::ptr::null_mut()) };
    let left = bounds.origin.x.floor();
    let bottom = bounds.origin.y.floor();
    let right = (bounds.origin.x + bounds.size.width).ceil();
    let top = (bounds.origin.y + bounds.size.height).ceil();
    if ![left, bottom, right, top]
        .iter()
        .all(|value| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(value))
        || right <= left
        || top <= bottom
    {
        return Err(render_failed("Core Text produced no usable image bounds"));
    }
    let width = right - left;
    let height = top - bottom;
    if width > f64::from(i32::MAX) || height > f64::from(i32::MAX) {
        return Err(render_failed(
            "Core Text image dimensions exceed PNG limits",
        ));
    }
    let width = width as u32;
    let height = height as u32;
    let row = width as usize * 4;
    let len = row
        .checked_mul(height as usize)
        .ok_or_else(|| render_failed("Core Text image dimensions overflow"))?;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(len)
        .map_err(|_| render_failed("could not allocate the Core Text image"))?;
    pixels.resize(len, 0);
    let space = unsafe { CGColorSpaceCreateWithName(kCGColorSpaceSRGB) };
    if space.is_null() {
        return Err(render_failed("could not create the sRGB color space"));
    }
    // The context borrows the pixel buffer. Release it before reading the resulting pixels.
    let context = unsafe {
        let context = CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            width as usize,
            height as usize,
            8,
            row,
            space,
            BYTE_ORDER_32_BIG | PREMULTIPLIED_LAST,
        );
        CGColorSpaceRelease(space);
        NonNull::new(context).map(BitmapContext)
    }
    .ok_or_else(|| render_failed("could not create the Core Text image context"))?;
    unsafe {
        CGContextSetTextPosition(context.0.as_ptr(), -left, -bottom);
        CTLineDraw(line, context.0.as_ptr());
    }
    drop(context);

    // PNG stores straight alpha. Core Graphics draws with premultiplied alpha.
    for pixel in pixels.chunks_exact_mut(4) {
        let [red, green, blue, alpha] = pixel else {
            unreachable!()
        };
        if *alpha == 0 {
            continue;
        }
        let alpha = u16::from(*alpha);
        for component in [red, green, blue] {
            *component = ((u16::from(*component) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }
    Image::checked(true, left as i32, top as i32, width, height, pixels)
}
