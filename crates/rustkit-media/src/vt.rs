//! VideoToolbox decode of the coded video frames a MediaSource holds (MEDIA-AVF
//! Milestone 2, `docs/design/MEDIA_AVF.md` §4.2): an H.264 `avcC` becomes a
//! `CMVideoFormatDescription`, each frame a `CMSampleBuffer`, and a
//! `VTDecompressionSession` gives back BGRA pixel buffers (§3.3's attributes), read out as
//! [`RgbaFrame`]s. Decoding is synchronous: [`VideoDecoder::decode`] returns the frames
//! the call produced.

use crate::host::{copy_bgra_tight, RgbaFrame};
use crate::mse::CodedFrame;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{
    kCFBooleanTrue, CFDictionary, CFMutableDictionary, CFRetained, CFString,
};
use objc2_core_media::{
    kCMBlockBufferAssureMemoryNowFlag, kCMVideoCodecType_H264, kCMVideoCodecType_HEVC,
    CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMSampleTimingInfo, CMTime,
    CMVideoCodecType, CMVideoFormatDescriptionCreate,
    CMVideoFormatDescriptionCreateFromH264ParameterSets,
    CMVideoFormatDescriptionCreateFromHEVCParameterSets, CMVideoFormatDescriptionGetDimensions,
};
use objc2_core_video::{
    kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_709_2,
    kCVImageBufferTransferFunctionKey, kCVImageBufferTransferFunction_ITU_R_709_2,
    kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_709_2,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA, CVImageBuffer,
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use objc2_video_toolbox::{
    kVTDecompressionPropertyKey_RealTime, VTDecodeFrameFlags, VTDecodeInfoFlags,
    VTDecompressionSession, VTSessionSetProperty,
};
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Why a decoder could not be made or a frame not decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VtError {
    /// The `avcC` record is cut short or has no SPS/PPS.
    BadConfig,
    /// An OS call failed with this status.
    Os(&'static str, i32),
}

/// The microsecond timescale sample times are given to VideoToolbox in.
const TIMESCALE: i32 = 1_000_000;

pub(crate) fn cm_time(seconds: f64) -> CMTime {
    // SAFETY: a plain constructor.
    unsafe { CMTime::new((seconds * TIMESCALE as f64).round() as i64, TIMESCALE) }
}

/// Sentinel in `min_pts_bits` meaning no PTS filter (convert every output frame).
const NO_MIN_PTS: u64 = f64::NEG_INFINITY.to_bits();

/// A hardware video decoder (H.264 or HEVC) for one stream configuration.
///
/// The output queue, error flag, and PTS filter live on the decoder itself rather than
/// per `decode` call: with B-frame reordering, VideoToolbox retains an earlier frame's
/// output handler until a later reference frame (or `finish_delayed_frames`) flushes it
/// from the DPB, so every handler must push into the session-wide queue.
pub struct VideoDecoder {
    format: CFRetained<CMFormatDescription>,
    session: CFRetained<VTDecompressionSession>,
    out: Arc<Mutex<Vec<(f64, RgbaFrame)>>>,
    failed: Arc<AtomicI32>,
    min_pts_bits: Arc<AtomicU64>,
}

/// The parameter sets and NAL length size of an AVCDecoderConfigurationRecord
/// (ISO 14496-15 §5.3.3.1).
fn avcc_parameter_sets(avcc: &[u8]) -> Option<(Vec<&[u8]>, i32)> {
    let length_size = i32::from(*avcc.get(4)? & 3) + 1;
    let mut at = 5;
    let mut sets = Vec::new();
    for mask in [0x1f, 0xff] {
        let count = usize::from(*avcc.get(at)? & mask);
        at += 1;
        for _ in 0..count {
            let len = usize::from(u16::from_be_bytes([*avcc.get(at)?, *avcc.get(at + 1)?]));
            at += 2;
            sets.push(avcc.get(at..at + len)?);
            at += len;
        }
    }
    (sets.len() >= 2).then_some((sets, length_size))
}

/// The parameter sets (VPS/SPS/PPS) and NAL length size of an HEVCDecoderConfigurationRecord
/// (ISO 14496-15 §8.3.3.1.2).
fn hvcc_parameter_sets(hvcc: &[u8]) -> Option<(Vec<&[u8]>, i32)> {
    if hvcc.len() < 23 {
        return None;
    }
    let length_size = i32::from(hvcc[21] & 3) + 1;
    let num_arrays = usize::from(hvcc[22]);
    let mut at = 23;
    let mut sets = Vec::new();
    for _ in 0..num_arrays {
        let _header = *hvcc.get(at)?;
        at += 1;
        let count = usize::from(u16::from_be_bytes([*hvcc.get(at)?, *hvcc.get(at + 1)?]));
        at += 2;
        for _ in 0..count {
            let len = usize::from(u16::from_be_bytes([*hvcc.get(at)?, *hvcc.get(at + 1)?]));
            at += 2;
            sets.push(hvcc.get(at..at + len)?);
            at += len;
        }
    }
    (sets.len() >= 3).then_some((sets, length_size))
}

impl VideoDecoder {
    /// A decoder for the H.264 stream `avcc` (the `avcC` box's payload) configures.
    pub fn h264(avcc: &[u8]) -> Result<VideoDecoder, VtError> {
        let (sets, length_size) = avcc_parameter_sets(avcc).ok_or(VtError::BadConfig)?;
        let pointers: Vec<NonNull<u8>> = sets.iter().map(|s| NonNull::from(*s).cast()).collect();
        let sizes: Vec<usize> = sets.iter().map(|s| s.len()).collect();
        let mut format: *const CMFormatDescription = ptr::null();
        // SAFETY: `pointers` and `sizes` hold `sets.len()` entries, each pointing at that many
        // bytes alive for the call; the out-pointer is a local.
        let status = unsafe {
            CMVideoFormatDescriptionCreateFromH264ParameterSets(
                None,
                sets.len(),
                NonNull::new_unchecked(pointers.as_ptr() as *mut NonNull<u8>),
                NonNull::new_unchecked(sizes.as_ptr() as *mut usize),
                length_size,
                NonNull::from(&mut format),
            )
        };
        let format = NonNull::new(format as *mut CMFormatDescription)
            .filter(|_| status == 0)
            .ok_or(VtError::Os(
                "CMVideoFormatDescriptionCreateFromH264ParameterSets",
                status,
            ))?;
        // SAFETY: a Create call's result is ours to release.
        let format = with_default_colour(unsafe { CFRetained::from_raw(format) }, kCMVideoCodecType_H264)?;
        Self::from_format(format)
    }

    /// A decoder for the HEVC stream `hvcc` (the `hvcC` box's payload) configures.
    pub fn hevc(hvcc: &[u8]) -> Result<VideoDecoder, VtError> {
        let (sets, length_size) = hvcc_parameter_sets(hvcc).ok_or(VtError::BadConfig)?;
        let pointers: Vec<NonNull<u8>> = sets.iter().map(|s| NonNull::from(*s).cast()).collect();
        let sizes: Vec<usize> = sets.iter().map(|s| s.len()).collect();
        let mut format: *const CMFormatDescription = ptr::null();
        // SAFETY: `pointers` and `sizes` hold `sets.len()` entries, each pointing at that many
        // bytes alive for the call; the out-pointer is a local.
        let status = unsafe {
            CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                None,
                sets.len(),
                NonNull::new_unchecked(pointers.as_ptr() as *mut NonNull<u8>),
                NonNull::new_unchecked(sizes.as_ptr() as *mut usize),
                length_size,
                None,
                NonNull::from(&mut format),
            )
        };
        let format = NonNull::new(format as *mut CMFormatDescription)
            .filter(|_| status == 0)
            .ok_or(VtError::Os(
                "CMVideoFormatDescriptionCreateFromHEVCParameterSets",
                status,
            ))?;
        // SAFETY: a Create call's result is ours to release.
        let format = with_default_colour(unsafe { CFRetained::from_raw(format) }, kCMVideoCodecType_HEVC)?;
        Self::from_format(format)
    }

    fn from_format(format: CFRetained<CMFormatDescription>) -> Result<VideoDecoder, VtError> {
        let attributes = bgra_attributes();
        // SAFETY: NSDictionary and CFDictionary are toll-free bridged.
        let attributes = unsafe { &*(&*attributes as *const _ as *const CFDictionary) };
        let mut session: *mut VTDecompressionSession = ptr::null_mut();
        // SAFETY: the format and attributes live for the call; no callback record, since
        // frames are decoded with an output handler.
        let status = unsafe {
            VTDecompressionSession::create(
                None,
                &format,
                None,
                Some(attributes),
                ptr::null(),
                NonNull::from(&mut session),
            )
        };
        let session = NonNull::new(session)
            .filter(|_| status == 0)
            .ok_or(VtError::Os("VTDecompressionSessionCreate", status))?;
        // SAFETY: as above.
        let session = unsafe { CFRetained::from_raw(session) };
        // Hint Apple Silicon's Media Engine that this session serves live playback rather
        // than offline transcoding. Best-effort: unsupported environments ignore it.
        // SAFETY: `session` is a live `VTDecompressionSession` (`VTSession` = `CFType`) and
        // `kCFBooleanTrue` is a static `CFBoolean`.
        unsafe {
            if let Some(cf_true) = kCFBooleanTrue {
                let _ = VTSessionSetProperty(
                    session.as_ref(),
                    kVTDecompressionPropertyKey_RealTime,
                    Some(cf_true.as_ref()),
                );
            }
        }
        Ok(VideoDecoder {
            format,
            session,
            out: Arc::default(),
            failed: Arc::default(),
            min_pts_bits: Arc::new(AtomicU64::new(NO_MIN_PTS)),
        })
    }

    /// Decodes `frame` (length-prefixed NAL units, as MP4 stores them) and returns the
    /// pictures it produced, with their presentation times in seconds. Data that does
    /// not decode (the call or a picture fails) is an error.
    pub fn decode(&mut self, frame: &CodedFrame) -> Result<Vec<(f64, RgbaFrame)>, VtError> {
        self.decode_since(frame, None)
    }

    /// Like [`Self::decode`], skipping CPU pixel conversion (`bgra_to_rgba`) for any
    /// emitted picture whose presentation time is strictly below `min_pts`. Used when
    /// catching up through reference frames so discarded frames do zero pixel copies.
    pub fn decode_since(
        &mut self,
        frame: &CodedFrame,
        min_pts: Option<f64>,
    ) -> Result<Vec<(f64, RgbaFrame)>, VtError> {
        objc2::rc::autoreleasepool(|_| self.decode_since_inner(frame, min_pts))
    }

    fn decode_since_inner(
        &mut self,
        frame: &CodedFrame,
        min_pts: Option<f64>,
    ) -> Result<Vec<(f64, RgbaFrame)>, VtError> {
        self.min_pts_bits.store(
            min_pts.map_or(NO_MIN_PTS, f64::to_bits),
            Ordering::Relaxed,
        );
        self.failed.store(0, Ordering::Relaxed);
        let sample = self.sample(frame)?;
        let sink = self.out.clone();
        let failure = self.failed.clone();
        let min_bits = self.min_pts_bits.clone();
        let handler = RcBlock::new(
            move |status: i32,
                  _info: VTDecodeInfoFlags,
                  image: *mut CVImageBuffer,
                  pts: CMTime,
                  _duration: CMTime| {
                if status != 0 {
                    failure.store(status, Ordering::Relaxed);
                    return;
                }
                if image.is_null() {
                    return;
                }
                let out_pts = pts.value as f64 / f64::from(pts.timescale);
                let floor = f64::from_bits(min_bits.load(Ordering::Relaxed));
                if out_pts < floor {
                    return;
                }
                // SAFETY: VideoToolbox hands a valid image buffer for the handler's duration.
                if let Some(picture) = unsafe { read_bgra(&*image) } {
                    sink.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((out_pts, picture));
                }
            },
        );
        // SAFETY: the sample buffer lives for the call; without the asynchronous flag the
        // handler runs before the call returns, on this thread.
        let status = unsafe {
            self.session.decode_frame_with_output_handler(
                &sample,
                VTDecodeFrameFlags(0),
                ptr::null_mut(),
                RcBlock::as_ptr(&handler),
            )
        };
        if status != 0 {
            return Err(VtError::Os("VTDecompressionSessionDecodeFrame", status));
        }
        // SAFETY: plain call on a live session.
        unsafe { self.session.wait_for_asynchronous_frames() };
        let failure = self.failed.load(Ordering::Relaxed);
        if failure != 0 {
            return Err(VtError::Os("VTDecompressionOutputHandler", failure));
        }
        let frames = std::mem::take(&mut *self.out.lock().unwrap_or_else(|e| e.into_inner()));
        Ok(frames)
    }

    /// Decodes a batch of coded frames asynchronously on VideoToolbox's hardware decode
    /// pipeline, issuing only one synchronization barrier at the end of the batch so
    /// multi-frame catch-up and B-frame reorder lookahead pipeline on Apple Silicon.
    pub fn decode_batch_since(
        &mut self,
        frames: &[&CodedFrame],
        min_pts: Option<f64>,
    ) -> Result<Vec<(f64, RgbaFrame)>, VtError> {
        if frames.is_empty() {
            return Ok(Vec::new());
        }
        objc2::rc::autoreleasepool(|_| self.decode_batch_since_inner(frames, min_pts))
    }

    fn decode_batch_since_inner(
        &mut self,
        frames: &[&CodedFrame],
        min_pts: Option<f64>,
    ) -> Result<Vec<(f64, RgbaFrame)>, VtError> {
        self.min_pts_bits.store(
            min_pts.map_or(NO_MIN_PTS, f64::to_bits),
            Ordering::Relaxed,
        );
        self.failed.store(0, Ordering::Relaxed);
        let sink = self.out.clone();
        let failure = self.failed.clone();
        let min_bits = self.min_pts_bits.clone();
        let handler = RcBlock::new(
            move |status: i32,
                  _info: VTDecodeInfoFlags,
                  image: *mut CVImageBuffer,
                  pts: CMTime,
                  _duration: CMTime| {
                if status != 0 {
                    failure.store(status, Ordering::Relaxed);
                    return;
                }
                if image.is_null() {
                    return;
                }
                let out_pts = pts.value as f64 / f64::from(pts.timescale);
                let floor = f64::from_bits(min_bits.load(Ordering::Relaxed));
                if out_pts < floor {
                    return;
                }
                // SAFETY: VideoToolbox hands a valid image buffer for the handler's duration.
                if let Some(picture) = unsafe { read_bgra(&*image) } {
                    sink.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((out_pts, picture));
                }
            },
        );
        for frame in frames {
            let sample = self.sample(frame)?;
            // SAFETY: `sample` lives for the submit call and `handler` is an `RcBlock`
            // retained by VideoToolbox until the asynchronous decode finishes.
            let status = unsafe {
                self.session.decode_frame_with_output_handler(
                    &sample,
                    VTDecodeFrameFlags::Frame_EnableAsynchronousDecompression,
                    ptr::null_mut(),
                    RcBlock::as_ptr(&handler),
                )
            };
            if status != 0 {
                // SAFETY: drain any previously submitted async frames before returning error.
                unsafe { self.session.wait_for_asynchronous_frames() };
                return Err(VtError::Os("VTDecompressionSessionDecodeFrame", status));
            }
        }
        // SAFETY: wait once for all asynchronously submitted frames in the batch.
        unsafe { self.session.wait_for_asynchronous_frames() };
        let failure = self.failed.load(Ordering::Relaxed);
        if failure != 0 {
            return Err(VtError::Os("VTDecompressionOutputHandler", failure));
        }
        let decoded = std::mem::take(&mut *self.out.lock().unwrap_or_else(|e| e.into_inner()));
        Ok(decoded)
    }

    /// Flushes any delayed frames held in VideoToolbox's B-frame reorder buffer (at GOP
    /// end or seek), discarding pictures below `min_pts`.
    pub fn finish_delayed_frames(
        &mut self,
        min_pts: Option<f64>,
    ) -> Result<Vec<(f64, RgbaFrame)>, VtError> {
        objc2::rc::autoreleasepool(|_| self.finish_delayed_frames_inner(min_pts))
    }

    fn finish_delayed_frames_inner(
        &mut self,
        min_pts: Option<f64>,
    ) -> Result<Vec<(f64, RgbaFrame)>, VtError> {
        self.min_pts_bits.store(
            min_pts.map_or(NO_MIN_PTS, f64::to_bits),
            Ordering::Relaxed,
        );
        self.failed.store(0, Ordering::Relaxed);
        // SAFETY: plain call on a live session; all retained output handlers write into
        // `self.out` / `self.failed`.
        let status = unsafe { self.session.finish_delayed_frames() };
        if status != 0 {
            return Err(VtError::Os("VTDecompressionSessionFinishDelayedFrames", status));
        }
        // SAFETY: plain call on a live session.
        unsafe { self.session.wait_for_asynchronous_frames() };
        let failure = self.failed.load(Ordering::Relaxed);
        if failure != 0 {
            return Err(VtError::Os("VTDecompressionOutputHandler", failure));
        }
        let frames = std::mem::take(&mut *self.out.lock().unwrap_or_else(|e| e.into_inner()));
        Ok(frames)
    }

    /// Flushes and discards any delayed frames held in VideoToolbox's internal B-frame
    /// reorder DPB without converting or copying pixels. Used before restarting a GOP on
    /// seek, GOP switch, or frame replacement so stale pictures cannot leak out later.
    pub fn flush_discard(&mut self) {
        objc2::rc::autoreleasepool(|_| {
            self.min_pts_bits
                .store(f64::INFINITY.to_bits(), Ordering::Relaxed);
            // SAFETY: `self.session` is live; setting `min_pts_bits` to `+inf` ensures
            // retained output handlers discard flushed buffers without locking or copying.
            unsafe {
                let _ = self.session.finish_delayed_frames();
                let _ = self.session.wait_for_asynchronous_frames();
            }
            self.failed.store(0, Ordering::Relaxed);
            let mut queued = self.out.lock().unwrap_or_else(|e| e.into_inner());
            for (_, old) in queued.drain(..) {
                crate::host::recycle_frame_buffer(old.rgba);
            }
        });
    }

    fn sample(&self, frame: &CodedFrame) -> Result<CFRetained<CMSampleBuffer>, VtError> {
        let len = frame.data.len();
        let block = block_buffer(&frame.data)?;
        let timing = CMSampleTimingInfo {
            duration: cm_time(frame.duration),
            presentationTimeStamp: cm_time(frame.pts),
            decodeTimeStamp: cm_time(frame.dts),
        };
        let mut sample: *mut CMSampleBuffer = ptr::null_mut();
        // SAFETY: one sample, one timing entry, one size entry, all locals alive for the call.
        let status = unsafe {
            CMSampleBuffer::create_ready(
                None,
                Some(&block),
                Some(&self.format),
                1,
                1,
                &timing,
                1,
                &len,
                NonNull::from(&mut sample),
            )
        };
        let sample = NonNull::new(sample)
            .filter(|_| status == 0)
            .ok_or(VtError::Os("CMSampleBufferCreateReady", status))?;
        // SAFETY: as above.
        Ok(unsafe { CFRetained::from_raw(sample) })
    }
}

/// A CoreMedia block buffer holding a copy of `data` (not empty).
pub(crate) fn block_buffer(data: &[u8]) -> Result<CFRetained<CMBlockBuffer>, VtError> {
    let len = data.len();
    if len == 0 {
        return Err(VtError::Os("CMBlockBufferCreateWithMemoryBlock", 0));
    }
    let mut block: *mut CMBlockBuffer = ptr::null_mut();
    // SAFETY: CoreMedia allocates `len` bytes itself (null memory block, assure now); the
    // out-pointer is a local.
    let status = unsafe {
        CMBlockBuffer::create_with_memory_block(
            None,
            ptr::null_mut(),
            len,
            None,
            ptr::null(),
            0,
            len,
            kCMBlockBufferAssureMemoryNowFlag,
            NonNull::from(&mut block),
        )
    };
    // SAFETY: a Create call's result is ours to release (taken before the status is
    // looked at, so a block made with a failing status is released too).
    let block = NonNull::new(block).map(|b| unsafe { CFRetained::from_raw(b) });
    let block = block
        .filter(|_| status == 0)
        .ok_or(VtError::Os("CMBlockBufferCreateWithMemoryBlock", status))?;
    // SAFETY: the block holds `len` bytes; the source is `len` bytes long.
    let status = unsafe {
        CMBlockBuffer::replace_data_bytes(
            NonNull::new_unchecked(data.as_ptr() as *mut c_void),
            &block,
            0,
            len,
        )
    };
    if status != 0 {
        return Err(VtError::Os("CMBlockBufferReplaceDataBytes", status));
    }
    Ok(block)
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        // SAFETY: the session is ours; invalidate before the last release, as VideoToolbox asks.
        unsafe { self.session.invalidate() };
    }
}

/// `format`, or when the stream does not say its YCbCr matrix (no VUI colour description;
/// CoreMedia reads it from the SPS), a copy saying BT.709. VideoToolbox would otherwise
/// convert a small picture with BT.601, and Chrome 148 takes an unsaid colour space as
/// BT.709: the receipt's magenta frame reads (255, 0, 254), where BT.601 gives red 233
/// for 255 (`docs/diagnostics/2026-12-07/media_mse_cft148.json`, `seek.pixel_at_155`).
fn with_default_colour(
    format: CFRetained<CMFormatDescription>,
    codec_type: CMVideoCodecType,
) -> Result<CFRetained<CMFormatDescription>, VtError> {
    // SAFETY: the statics are CoreVideo's constant strings; the dictionary is ours, and the
    // values set in it are CFStrings it retains.
    unsafe {
        if format.extension(kCVImageBufferYCbCrMatrixKey).is_some() {
            return Ok(format);
        }
        let extensions = format.extensions();
        let dict = CFMutableDictionary::new_copy(None, 0, extensions.as_deref())
            .ok_or(VtError::Os("CFDictionaryCreateMutableCopy", 0))?;
        for (key, value) in [
            (
                kCVImageBufferYCbCrMatrixKey,
                kCVImageBufferYCbCrMatrix_ITU_R_709_2,
            ),
            (
                kCVImageBufferColorPrimariesKey,
                kCVImageBufferColorPrimaries_ITU_R_709_2,
            ),
            (
                kCVImageBufferTransferFunctionKey,
                kCVImageBufferTransferFunction_ITU_R_709_2,
            ),
        ] {
            CFMutableDictionary::set_value(
                Some(&dict),
                key as *const CFString as *const c_void,
                value as *const CFString as *const c_void,
            );
        }
        let size = CMVideoFormatDescriptionGetDimensions(&format);
        let mut out: *const CMFormatDescription = ptr::null();
        let status = CMVideoFormatDescriptionCreate(
            None,
            codec_type,
            size.width,
            size.height,
            Some(&dict),
            NonNull::from(&mut out),
        );
        let out = NonNull::new(out as *mut CMFormatDescription)
            .filter(|_| status == 0)
            .ok_or(VtError::Os("CMVideoFormatDescriptionCreate", status))?;
        Ok(CFRetained::from_raw(out))
    }
}

/// Pixel buffers in IOSurface-backed, Metal-compatible BGRA, matching `avf_host` (§3.3).
fn bgra_attributes() -> Retained<NSDictionary<NSString, AnyObject>> {
    // SAFETY: CFString and NSString are toll-free bridged; the keys are static.
    let key = |k: &'static CFString| -> &'static NSString {
        unsafe { &*(k as *const CFString as *const NSString) }
    };
    let (format, metal, surface) = unsafe {
        (
            key(kCVPixelBufferPixelFormatTypeKey),
            key(kCVPixelBufferMetalCompatibilityKey),
            key(kCVPixelBufferIOSurfacePropertiesKey),
        )
    };
    let format_value = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
    let metal_value = NSNumber::new_bool(true);
    let surface_value: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::new();
    let values: [&AnyObject; 3] = [&format_value, &metal_value, &surface_value];
    NSDictionary::from_slices(&[format, metal, surface], &values)
}

/// A BGRA pixel buffer's pixels as RGBA.
unsafe fn read_bgra(buffer: &CVImageBuffer) -> Option<RgbaFrame> {
    unsafe {
        if CVPixelBufferGetPixelFormatType(buffer) != kCVPixelFormatType_32BGRA {
            return None;
        }
        if CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) != 0 {
            return None;
        }
        let width = CVPixelBufferGetWidth(buffer);
        let height = CVPixelBufferGetHeight(buffer);
        let stride = CVPixelBufferGetBytesPerRow(buffer);
        let base = CVPixelBufferGetBaseAddress(buffer) as *const u8;
        let frame =
            (!base.is_null() && width > 0 && height > 0 && stride >= width * 4).then(|| {
                // SAFETY: the buffer is locked, and holds `height` rows of `stride` bytes.
                let bytes = std::slice::from_raw_parts(base, stride * height);
                RgbaFrame {
                    width: width as u32,
                    height: height as u32,
                    rgba: copy_bgra_tight(bytes, width, height, stride),
                    bgra: true,
                }
            });
        CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly);
        frame
    }
}

#[cfg(test)]
mod tests {
    //! Run by `cargo test -p rustkit-media --lib` on macOS: the MSE fixtures' video
    //! decoded through VideoToolbox, each frame checked against the colour the fixture
    //! generator drew (tools/media_fixtures/make_mse_fixtures.swift, COLOURS).
    use super::*;
    use crate::fmp4::Codec;
    use crate::mse::SourceBuffer;

    const COLOURS: [[u8; 3]; 10] = [
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 0],
        [0, 255, 255],
        [255, 0, 255],
        [255, 255, 255],
        [0, 0, 0],
        [255, 128, 0],
        [128, 0, 255],
    ];

    fn fixture(path: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/../../fixtures/media/mse/{path}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    fn fed(dir: &str) -> SourceBuffer {
        let mut sb = SourceBuffer::new();
        sb.append(&fixture(&format!("{dir}/init.mp4"))).unwrap();
        for n in 1..=4 {
            sb.append(&fixture(&format!("{dir}/seg{n}.m4s"))).unwrap();
        }
        sb
    }

    fn centre(f: &RgbaFrame) -> [u8; 3] {
        f.pixel_rgb(f.width / 2, f.height / 2)
    }

    /// Decodes every video frame of `dir` and checks size, order and colour. H.264 at 4:2:0
    /// moves a solid colour by a few levels, so each channel gets a tolerance.
    fn decodes(dir: &str, size: (u32, u32)) {
        let sb = fed(dir);
        let Some(Codec::Avc(avcc)) = sb.codec(true) else {
            panic!("{dir}: no H.264 track")
        };
        let mut decoder = VideoDecoder::h264(avcc).unwrap();
        let frames = sb.frames(true);
        assert_eq!(frames.len(), 40, "{dir}: 4 s at 10 fps");
        let mut last = f64::NEG_INFINITY;
        for (n, frame) in frames.iter().enumerate() {
            let out = decoder.decode(frame).unwrap();
            assert_eq!(
                out.len(),
                1,
                "{dir} frame {n}: one picture per frame (all sync, no reordering)"
            );
            let (pts, picture) = &out[0];
            assert!(
                (pts - frame.pts).abs() < 1e-5 && *pts > last,
                "{dir} frame {n}: pts {pts}"
            );
            last = *pts;
            assert_eq!((picture.width, picture.height), size, "{dir} frame {n}");
            let got = centre(picture);
            let want = COLOURS[n % COLOURS.len()];
            assert!(
                got.iter()
                    .zip(want)
                    .all(|(g, w)| (i32::from(*g) - i32::from(w)).abs() <= 4),
                "{dir} frame {n}: centre {got:?}, drawn {want:?}"
            );
        }
    }

    #[test]
    fn the_muxed_fixture_decodes_to_its_colours() {
        decodes("av", (64, 48));
    }

    /// The picture a time shows, decoded as the engine decodes it (`decode_shown`): the
    /// run from its sync frame, with the configuration `video_run` gives for that run.
    fn shown_size(sb: &SourceBuffer, t: f64) -> Result<(u32, u32), String> {
        let (codec, frames, shown) = sb.video_run(t).ok_or("no run")?;
        let Codec::Avc(avcc) = codec else {
            return Err("no H.264 track".into());
        };
        let mut decoder = VideoDecoder::h264(avcc).map_err(|e| format!("{e:?}"))?;
        let mut last = None;
        for frame in frames {
            for (pts, picture) in decoder.decode(frame).map_err(|e| format!("{e:?}"))? {
                if (pts - shown).abs() < 1e-3 {
                    last = Some((picture.width, picture.height));
                }
            }
        }
        last.ok_or_else(|| "no picture".into())
    }

    /// A quality switch (YouTube, real window 12-08: 480p, then a 1080p init segment
    /// while the position was still in the 480p frames, then MEDIA_ERR_DECODE at the
    /// next frame shown). The frames buffered before a new init segment were coded with
    /// the old configuration and must decode with it, and the new ones with the new one.
    #[test]
    fn frames_from_before_a_quality_switch_decode_with_their_own_configuration() {
        let mut sb = SourceBuffer::new();
        sb.append(&fixture("v64/init.mp4")).unwrap();
        sb.append(&fixture("v64/seg1.m4s")).unwrap();
        sb.append(&fixture("v64/seg2.m4s")).unwrap();
        sb.append(&fixture("v128/init.mp4")).unwrap();
        sb.append(&fixture("v128/seg3.m4s")).unwrap();
        sb.append(&fixture("v128/seg4.m4s")).unwrap();
        assert_eq!(
            shown_size(&sb, 0.55),
            Ok((64, 48)),
            "a v64 frame, before the switch"
        );
        assert_eq!(
            shown_size(&sb, 1.55),
            Ok((64, 48)),
            "a v64 frame, before the switch"
        );
        assert_eq!(
            shown_size(&sb, 2.55),
            Ok((128, 96)),
            "a v128 frame, after the switch"
        );
        assert_eq!(
            shown_size(&sb, 3.55),
            Ok((128, 96)),
            "a v128 frame, after the switch"
        );
    }

    #[test]
    fn both_video_renditions_decode_at_their_sizes() {
        decodes("v64", (64, 48));
        decodes("v128", (128, 96));
    }

    #[test]
    fn a_short_avcc_is_a_config_error() {
        assert_eq!(
            VideoDecoder::h264(&[1, 0x42, 0xc0, 0x0a, 0xff, 0xe1]).err(),
            Some(VtError::BadConfig)
        );
    }
}
