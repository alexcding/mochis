//! Decodes the gateway's HEVC video with the Mac's hardware decoder, into frames Rune draws without a copy.
//!
//! A frame is its NAL units, each after a 4-byte length; a keyframe starts with `sets` parameter sets (VPS, SPS,
//! PPS), from which the decoder is made again when they change.
use anyhow::{Result, bail, ensure};
use rune::native_surface::macos::PixelBuffer;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

type CFTypeRef = *const c_void;
type OSStatus = i32;

#[repr(C)]
#[derive(Clone, Copy)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

#[repr(C)]
struct OutputCallback {
    callback: extern "C" fn(*mut c_void, *mut c_void, OSStatus, u32, *mut c_void, CMTime, CMTime),
    refcon: *mut c_void,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    static kCFBooleanTrue: CFTypeRef;
    fn CFRelease(cf: CFTypeRef);
    fn CFDictionaryCreate(allocator: CFTypeRef, keys: *const CFTypeRef, values: *const CFTypeRef, count: isize, key_callbacks: *const u8, value_callbacks: *const u8) -> CFTypeRef;
    fn CFNumberCreate(allocator: CFTypeRef, kind: isize, value: *const c_void) -> CFTypeRef;
}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: CFTypeRef;
    static kCVPixelBufferIOSurfacePropertiesKey: CFTypeRef;
    static kCVPixelBufferMetalCompatibilityKey: CFTypeRef;
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMVideoFormatDescriptionCreateFromHEVCParameterSets(
        allocator: CFTypeRef,
        count: usize,
        pointers: *const *const u8,
        sizes: *const usize,
        nal_length: i32,
        extensions: CFTypeRef,
        out: *mut CFTypeRef,
    ) -> OSStatus;
    fn CMBlockBufferCreateWithMemoryBlock(
        allocator: CFTypeRef,
        block: *mut c_void,
        length: usize,
        block_allocator: CFTypeRef,
        source: *const c_void,
        offset: usize,
        data_length: usize,
        flags: u32,
        out: *mut CFTypeRef,
    ) -> OSStatus;
    fn CMBlockBufferReplaceDataBytes(source: *const c_void, destination: CFTypeRef, offset: usize, length: usize) -> OSStatus;
    fn CMSampleBufferCreateReady(
        allocator: CFTypeRef,
        data: CFTypeRef,
        format: CFTypeRef,
        samples: isize,
        timings: isize,
        timing: *const c_void,
        sizes_count: isize,
        sizes: *const usize,
        out: *mut CFTypeRef,
    ) -> OSStatus;
}

#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {
    fn VTDecompressionSessionCreate(allocator: CFTypeRef, format: CFTypeRef, decoder: CFTypeRef, attributes: CFTypeRef, callback: *const OutputCallback, out: *mut CFTypeRef) -> OSStatus;
    fn VTDecompressionSessionDecodeFrame(session: CFTypeRef, sample: CFTypeRef, flags: u32, refcon: *mut c_void, info: *mut u32) -> OSStatus;
    fn VTDecompressionSessionInvalidate(session: CFTypeRef);
}

/// `kCVPixelFormatType_32BGRA` and `kCFNumberSInt32Type`.
const BGRA: i32 = 0x4247_5241;
const SINT32: isize = 3;

/// A CoreFoundation object, released when dropped.
struct Owned(CFTypeRef);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: made by a Create function, so this holds a reference of its own.
            unsafe { CFRelease(self.0) }
        }
    }
}

// SAFETY: CoreFoundation objects are retained and released from any thread; each is used by one at a time here.
unsafe impl Send for Owned {}

pub struct Decoder {
    sets: Vec<Vec<u8>>,
    format: Option<Owned>,
    session: Option<Owned>,
}

// SAFETY: the decoder is used from one thread at a time.
unsafe impl Send for Decoder {}

extern "C" fn decoded(_: *mut c_void, frame: *mut c_void, status: OSStatus, _: u32, image: *mut c_void, _: CMTime, _: CMTime) {
    if status != 0 || image.is_null() {
        return;
    }
    // SAFETY: `frame` is the slot that `decode` passed, alive while it waits for the synchronous decode; the image
    // buffer is live for this call, and `from_raw` retains it.
    unsafe { *frame.cast::<Option<PixelBuffer>>() = PixelBuffer::from_raw(image).ok() }
}

impl Decoder {
    pub fn new() -> Self {
        Self { sets: vec![], format: None, session: None }
    }

    /// Decodes one frame. Err means the decoder lost track, and wants a keyframe.
    pub fn decode(&mut self, sets: usize, body: &[u8]) -> Result<PixelBuffer> {
        let mut units = vec![];
        let mut at = 0;
        while at < body.len() {
            ensure!(at + 4 <= body.len(), "A broken frame");
            let length = u32::from_be_bytes(body[at..at + 4].try_into()?) as usize;
            ensure!(at + 4 + length <= body.len(), "A broken frame");
            units.push(at..at + 4 + length);
            at += 4 + length;
        }
        ensure!(units.len() > sets, "A frame without a picture");
        if sets > 0 {
            let new: Vec<Vec<u8>> = units[..sets].iter().map(|r| body[r.start + 4..r.end].to_vec()).collect();
            if new != self.sets || self.session.is_none() {
                self.start(new)?;
            }
        }
        let (Some(format), Some(session)) = (&self.format, &self.session) else { bail!("Waiting for a keyframe") };
        // The picture's own units, with their lengths, as one sample.
        let picture = &body[units[sets].start..];
        let mut block: CFTypeRef = null();
        let mut sample: CFTypeRef = null();
        let mut out: Option<PixelBuffer> = None;
        // SAFETY: plain CoreMedia and VideoToolbox calls; every object made is released by `Owned`, `picture` outlives
        // the copy into the block, and the decode is synchronous, so `out` outlives the callback.
        unsafe {
            let status = CMBlockBufferCreateWithMemoryBlock(null(), null_mut(), picture.len(), null(), null(), 0, picture.len(), 0, &mut block);
            ensure!(status == 0, "No memory for a frame ({status})");
            let block = Owned(block);
            let status = CMBlockBufferReplaceDataBytes(picture.as_ptr().cast(), block.0, 0, picture.len());
            ensure!(status == 0, "A frame didn't copy ({status})");
            let size = picture.len();
            let status = CMSampleBufferCreateReady(null(), block.0, format.0, 1, 0, null(), 1, &size, &mut sample);
            ensure!(status == 0, "A frame didn't fit ({status})");
            let sample = Owned(sample);
            let status = VTDecompressionSessionDecodeFrame(session.0, sample.0, 0, (&raw mut out).cast(), null_mut());
            if status != 0 {
                // The decoder may be broken for good, after sleep or a GPU change: the keyframe asked for makes another.
                self.drop_session();
                bail!("A frame didn't decode ({status})")
            }
        }
        match out {
            Some(frame) => Ok(frame),
            None => {
                self.drop_session();
                bail!("A frame didn't decode")
            }
        }
    }

    fn drop_session(&mut self) {
        if let Some(session) = self.session.take() {
            // SAFETY: the session is live until `Owned` releases it after this.
            unsafe { VTDecompressionSessionInvalidate(session.0) }
        }
    }

    fn start(&mut self, sets: Vec<Vec<u8>>) -> Result<()> {
        self.drop_session();
        self.format = None;
        let pointers: Vec<*const u8> = sets.iter().map(|s| s.as_ptr()).collect();
        let sizes: Vec<usize> = sets.iter().map(Vec::len).collect();
        let mut format: CFTypeRef = null();
        let mut session: CFTypeRef = null();
        // SAFETY: the parameter sets outlive the call, which copies them; the attributes are made and released here.
        unsafe {
            let status = CMVideoFormatDescriptionCreateFromHEVCParameterSets(null(), sets.len(), pointers.as_ptr(), sizes.as_ptr(), 4, null(), &mut format);
            ensure!(status == 0, "The video's settings didn't read ({status})");
            let format = Owned(format);
            // BGRA in an IOSurface that Metal reads, so Rune draws the decoder's own frames.
            let kind = BGRA;
            let bgra = Owned(CFNumberCreate(null(), SINT32, (&raw const kind).cast()));
            let none = Owned(CFDictionaryCreate(null(), null(), null(), 0, &raw const kCFTypeDictionaryKeyCallBacks, &raw const kCFTypeDictionaryValueCallBacks));
            let keys = [kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey];
            let values = [bgra.0, none.0, kCFBooleanTrue];
            let attributes = Owned(CFDictionaryCreate(null(), keys.as_ptr(), values.as_ptr(), 3, &raw const kCFTypeDictionaryKeyCallBacks, &raw const kCFTypeDictionaryValueCallBacks));
            let callback = OutputCallback { callback: decoded, refcon: null_mut() };
            let status = VTDecompressionSessionCreate(null(), format.0, null(), attributes.0, &callback, &mut session);
            ensure!(status == 0, "This Mac can't decode the gateway's video ({status})");
            self.format = Some(format);
            self.session = Some(Owned(session));
        }
        self.sets = sets;
        Ok(())
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.drop_session()
    }
}
