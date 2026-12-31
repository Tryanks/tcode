use crate::Image;
use std::ptr;
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, RPC_E_CHANGED_MODE},
        Graphics::Imaging::*,
        System::Com::{StructuredStorage::*, *},
    },
    core::{Interface, Result, w},
};

struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}

fn orientation(frame: &IWICBitmapFrameDecode) -> WICBitmapTransformOptions {
    // JPEG holds IFD0 under APP1, TIFF exposes it directly.
    let Ok(reader) = (unsafe { frame.GetMetadataQueryReader() }) else {
        return WICBitmapTransformRotate0;
    };
    for key in [w!("/app1/ifd/{ushort=274}"), w!("/ifd/{ushort=274}")] {
        let mut value = PROPVARIANT::default();
        let code = unsafe {
            let result = reader
                .GetMetadataByName(key, &mut value)
                .and_then(|()| PropVariantToUInt16(&value));
            let _ = PropVariantClear(&mut value);
            result
        };
        if let Ok(code) = code {
            return match code {
                2 => WICBitmapTransformFlipHorizontal,
                3 => WICBitmapTransformRotate180,
                4 => WICBitmapTransformFlipVertical,
                5 => WICBitmapTransformOptions(
                    WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0,
                ),
                6 => WICBitmapTransformRotate90,
                7 => WICBitmapTransformOptions(
                    WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0,
                ),
                8 => WICBitmapTransformRotate270,
                _ => WICBitmapTransformRotate0,
            };
        }
    }
    WICBitmapTransformRotate0
}

fn decode(bytes: &[u8]) -> Result<Image> {
    // WIC borrows the encoded buffer until the stream is released. All COM
    // references, including the stream, are local to this synchronous decode.
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        if init != RPC_E_CHANGED_MODE {
            init.ok()?
        }
        let _apartment = Apartment(init.is_ok());
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let frame = wic
            .CreateDecoderFromStream(&stream, ptr::null(), WICDecodeMetadataCacheOnDemand)?
            .GetFrame(0)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height)?;
        if width == 0
            || height == 0
            || width > 16384
            || height > 16384
            || width * height > 64 * 1024 * 1024
        {
            return Err(E_INVALIDARG.into());
        }
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None,
            0.,
            WICBitmapPaletteTypeCustom,
        )?;
        let angle = orientation(&frame);
        let source: IWICBitmapSource = if angle != WICBitmapTransformRotate0 {
            let rotated = wic.CreateBitmapFlipRotator()?;
            rotated.Initialize(&converter, angle)?;
            rotated.cast()?
        } else {
            converter.cast()?
        };
        source.GetSize(&mut width, &mut height)?;
        let mut pixels = vec![0; (width * height * 4) as usize];
        source.CopyPixels(ptr::null(), width * 4, &mut pixels)?;
        Ok(Image {
            width,
            height,
            pixels: pixels.into(),
        })
    }
}

/// Decode a WIC-supported image into straight RGBA, honoring EXIF orientation.
pub fn decode_image(bytes: &[u8]) -> std::result::Result<Image, String> {
    if bytes.is_empty() || bytes.len() > u32::MAX as usize {
        return Err("Invalid WIC image length".into());
    }
    decode(bytes).map_err(|e| format!("WIC image decode failed: {e}"))
}
