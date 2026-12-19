//! Linux display backends: DRM/KMS dumb-buffer output with a `/dev/fb0`
//! fallback.
//!
//! This marked hardware FFI crate allows `unsafe`: DRM ioctls, mmap, fbdev
//! ioctls, and pixel packing. Every unsafe block has a `// SAFETY:` comment.
//! Other crates stay free of unsafe code. The KMS backend creates a dumb
//! scanout buffer, sets a mode through `DRM_IOCTL_MODE_SETCRTC`, and marks
//! full-screen damage on flush; if `/dev/dri/card0` is unavailable the
//! framebuffer backend is used instead.
//!
//! Owner: RustyOS platform team (M0: lead systems engineer).

#![allow(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]

use design_tokens::Color;
use glass_render::Canvas;

/// Bit layout of one color channel in a framebuffer pixel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Channel {
    pub offset: u32,
    pub length: u32,
}

/// Resolved framebuffer geometry and channel layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FramebufferInfo {
    pub width: u32,
    pub height: u32,
    /// Bytes between the start of one scanline and the next.
    pub stride: u32,
    pub bits_per_pixel: u32,
    pub red: Channel,
    pub green: Channel,
    pub blue: Channel,
}

impl FramebufferInfo {
    pub fn bytes_per_pixel(&self) -> u32 {
        self.bits_per_pixel.div_ceil(8)
    }
}

/// Pack one RGB pixel using the framebuffer channel layout.
pub fn pack_pixel(info: &FramebufferInfo, r: u8, g: u8, b: u8) -> u32 {
    fn channel(value: u8, ch: Channel) -> u32 {
        if ch.length == 0 || ch.offset >= 32 {
            return 0;
        }
        let max = if ch.length >= 32 {
            u32::MAX
        } else {
            (1u32 << ch.length) - 1
        };
        let scaled = (value as u32 * max + 127) / 255;
        let len = ch.length.min(32 - ch.offset);
        let mask = if len >= 32 {
            u32::MAX
        } else {
            (1u32 << len) - 1
        };
        (scaled & mask) << ch.offset
    }
    channel(r, info.red) | channel(g, info.green) | channel(b, info.blue)
}

/// Mapped Linux display buffer (DRM/KMS dumb buffer or fbdev). Dropping
/// unmaps the buffer and releases the dumb buffer.
pub struct Framebuffer {
    #[cfg(target_os = "linux")]
    ptr: *mut u8,
    #[cfg(target_os = "linux")]
    len: usize,
    #[cfg(target_os = "linux")]
    drm: Option<DrmState>,
    info: FramebufferInfo,
}

#[cfg(target_os = "linux")]
struct DrmBuffer {
    ptr: *mut u8,
    len: usize,
    handle: u32,
    fb_id: u32,
    pitch: u32,
}

#[cfg(target_os = "linux")]
struct DrmState {
    file: std::fs::File,
    crtc_id: u32,
    connector_id: u32,
    mode: DrmModeModeinfo,
    buffers: [DrmBuffer; 2],
    /// Index of the buffer currently scanned out.
    active: usize,
    /// True while page flips are used for vblank-synchronised presentation.
    page_flip: bool,
    flip_seq: u32,
    width: u32,
    height: u32,
}

// SAFETY: the mapped framebuffer is owned exclusively by this value; moving the
// owner to another thread does not create aliasing.
unsafe impl Send for Framebuffer {}

impl Framebuffer {
    /// Open the DRM/KMS backend when `/dev/dri/card0` is available, else
    /// fall back to `/dev/fb0`.
    #[cfg(target_os = "linux")]
    pub fn open_default() -> Result<Self, String> {
        match Self::open_drm_path("/dev/dri/card0") {
            Ok(fb) => Ok(fb),
            Err(drm_error) => Self::open_path("/dev/fb0")
                .map_err(|fbdev_error| format!("DRM/KMS: {drm_error}; fbdev: {fbdev_error}")),
        }
    }

    /// Which display backend is in use: `drm` or `fbdev`.
    pub fn backend(&self) -> &'static str {
        #[cfg(target_os = "linux")]
        {
            if self.drm.is_some() {
                "drm"
            } else {
                "fbdev"
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            "none"
        }
    }

    /// How frames are synchronised on the active backend: `page-flip`
    /// (DRM page flip with a vblank completion event), `dirtyfb` (DRM
    /// fallback when page flips are unavailable), or `fbdev`.
    pub fn sync_mode(&self) -> &'static str {
        #[cfg(target_os = "linux")]
        {
            match &self.drm {
                Some(drm) if drm.page_flip => "page-flip",
                Some(_) => "dirtyfb",
                None => "fbdev",
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            "none"
        }
    }

    /// Open a specific framebuffer device node.
    #[cfg(target_os = "linux")]
    pub fn open_path(path: &str) -> Result<Self, String> {
        use std::os::unix::fs::OpenOptionsExt;
        use std::os::unix::io::AsRawFd;

        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(path)
            .map_err(|e| format!("cannot open {path}: {e}"))?;
        let fd = file.as_raw_fd();
        // SAFETY: FbVarScreeninfo is a plain-old-data C struct; all-zero bits
        // are a valid initial value and the kernel overwrites it on success.
        let mut var: FbVarScreeninfo = unsafe { std::mem::zeroed() };
        // SAFETY: fd is an open framebuffer handle and &mut var is a valid
        // writable pointer for the size of the kernel fb_var_screeninfo struct.
        let rc = unsafe { libc::ioctl(fd, FBIOGET_VSCREENINFO as _, &mut var) };
        if rc != 0 {
            return Err(format!(
                "FBIOGET_VSCREENINFO failed on {path}: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: FbFixScreeninfo is plain-old-data; the kernel fills all fields.
        let mut fix: FbFixScreeninfo = unsafe { std::mem::zeroed() };
        // SAFETY: fd is an open framebuffer handle and &mut fix points to a
        // writable buffer with the layout of the kernel fb_fix_screeninfo.
        let rc = unsafe { libc::ioctl(fd, FBIOGET_FSCREENINFO as _, &mut fix) };
        if rc != 0 {
            return Err(format!(
                "FBIOGET_FSCREENINFO failed on {path}: {}",
                std::io::Error::last_os_error()
            ));
        }
        if var.xres == 0 || var.yres == 0 || fix.line_length == 0 {
            return Err(format!("{path} reports an empty framebuffer mode"));
        }
        let info = FramebufferInfo {
            width: var.xres,
            height: var.yres,
            stride: fix.line_length,
            bits_per_pixel: var.bits_per_pixel,
            red: Channel {
                offset: var.red.offset,
                length: var.red.length,
            },
            green: Channel {
                offset: var.green.offset,
                length: var.green.length,
            },
            blue: Channel {
                offset: var.blue.offset,
                length: var.blue.length,
            },
        };
        if !matches!(info.bits_per_pixel, 16 | 24 | 32) {
            return Err(format!(
                "unsupported framebuffer depth {} bpp (need 16, 24, or 32)",
                info.bits_per_pixel
            ));
        }
        let len = (fix.line_length as usize)
            .checked_mul(var.yres_virtual as usize)
            .ok_or_else(|| "framebuffer size overflow".to_string())?;
        if len == 0 {
            return Err(format!("{path} reports a zero-length mapping"));
        }
        // SAFETY: mmap maps the framebuffer's shared memory read/write at the
        // requested length; the returned pointer is checked against MAP_FAILED.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if ptr.is_null() || ptr as isize == -1 {
            return Err(format!(
                "mmap of {path} failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Self {
            ptr: ptr as *mut u8,
            len,
            drm: None,
            info,
        })
    }

    /// Set up two KMS dumb buffers on a DRM card, present the first with
    /// SETCRTC, and draw into the second. Flushes page-flip the back buffer at
    /// vblank when the driver supports it.
    #[cfg(target_os = "linux")]
    fn open_drm_path(path: &str) -> Result<Self, String> {
        use std::os::unix::fs::OpenOptionsExt;
        use std::os::unix::io::AsRawFd;

        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(path)
            .map_err(|e| format!("cannot open {path}: {e}"))?;
        let fd = file.as_raw_fd();

        // Query card resources, then fetch the ID arrays.
        let mut res = DrmModeCardRes::default();
        drm_ioctl(fd, DRM_IOCTL_MODE_GETRESOURCES, &mut res)
            .map_err(|e| format!("GETRESOURCES on {path}: {e}"))?;
        if res.count_crtcs == 0 || res.count_connectors == 0 {
            return Err(format!("{path} has no CRTC or connector"));
        }
        let mut fbs = vec![0u32; res.count_fbs as usize];
        let mut crtcs = vec![0u32; res.count_crtcs as usize];
        let mut connectors = vec![0u32; res.count_connectors as usize];
        let mut encoders = vec![0u32; res.count_encoders as usize];
        res.fb_id_ptr = fbs.as_mut_ptr() as u64;
        res.crtc_id_ptr = crtcs.as_mut_ptr() as u64;
        res.connector_id_ptr = connectors.as_mut_ptr() as u64;
        res.encoder_id_ptr = encoders.as_mut_ptr() as u64;
        drm_ioctl(fd, DRM_IOCTL_MODE_GETRESOURCES, &mut res)
            .map_err(|e| format!("GETRESOURCES ids on {path}: {e}"))?;
        crtcs.truncate((res.count_crtcs as usize).min(crtcs.len()));
        connectors.truncate((res.count_connectors as usize).min(connectors.len()));

        // Find one connected connector with a usable mode, its encoder, and
        // its CRTC (or a compatible free CRTC).
        let mut chosen: Option<(DrmModeModeinfo, u32, u32)> = None;
        for &connector_id in &connectors {
            let mut c = DrmModeGetConnector {
                connector_id,
                ..Default::default()
            };
            if drm_ioctl(fd, DRM_IOCTL_MODE_GETCONNECTOR, &mut c).is_err() {
                continue;
            }
            if c.connection != DRM_MODE_CONNECTED || c.count_modes == 0 {
                continue;
            }
            let mut modes = vec![DrmModeModeinfo::default(); c.count_modes as usize];
            let mut conn_encoders = vec![0u32; c.count_encoders as usize];
            let mut props = vec![0u32; c.count_props as usize];
            let mut prop_values = vec![0u64; c.count_props as usize];
            c.modes_ptr = modes.as_mut_ptr() as u64;
            c.encoders_ptr = conn_encoders.as_mut_ptr() as u64;
            c.props_ptr = props.as_mut_ptr() as u64;
            c.prop_values_ptr = prop_values.as_mut_ptr() as u64;
            c.count_modes = modes.len() as u32;
            c.count_props = props.len() as u32;
            c.count_encoders = conn_encoders.len() as u32;
            if drm_ioctl(fd, DRM_IOCTL_MODE_GETCONNECTOR, &mut c).is_err() {
                continue;
            }
            modes.truncate((c.count_modes as usize).min(modes.len()));
            conn_encoders.truncate((c.count_encoders as usize).min(conn_encoders.len()));
            let Some(mode) = modes
                .iter()
                .find(|m| {
                    (m.type_ & DRM_MODE_TYPE_PREFERRED) != 0 && m.hdisplay > 0 && m.vdisplay > 0
                })
                .or_else(|| modes.iter().find(|m| m.hdisplay > 0 && m.vdisplay > 0))
                .copied()
            else {
                continue;
            };
            let encoder_id = if c.encoder_id != 0 {
                c.encoder_id
            } else {
                conn_encoders.first().copied().unwrap_or(0)
            };
            if encoder_id == 0 {
                continue;
            }
            let mut encoder = DrmModeGetEncoder {
                encoder_id,
                ..Default::default()
            };
            if drm_ioctl(fd, DRM_IOCTL_MODE_GETENCODER, &mut encoder).is_err() {
                continue;
            }
            let mut crtc_id = encoder.crtc_id;
            if crtc_id == 0 {
                for (index, &id) in crtcs.iter().enumerate() {
                    if index < 32 && (encoder.possible_crtcs & (1u32 << index)) != 0 {
                        crtc_id = id;
                        break;
                    }
                }
            }
            if crtc_id == 0 {
                continue;
            }
            chosen = Some((mode, connector_id, crtc_id));
            break;
        }
        let Some((mode, connector_id, crtc_id)) = chosen else {
            return Err(format!(
                "{path} has no connected connector with a usable mode"
            ));
        };
        let width = u32::from(mode.hdisplay);
        let height = u32::from(mode.vdisplay);

        // Create and map two 32-bit XRGB8888 dumb buffers for page flipping.
        let mut buffers: Vec<DrmBuffer> = Vec::with_capacity(2);
        for index in 0..2 {
            match create_drm_buffer(fd, width, height) {
                Ok(buffer) => buffers.push(buffer),
                Err(error) => {
                    for buffer in buffers {
                        cleanup_drm_buffer(fd, buffer);
                    }
                    return Err(format!("buffer {index}: {error}"));
                }
            }
        }
        let buffer_array: [DrmBuffer; 2] = buffers
            .try_into()
            .map_err(|_| "could not allocate two DRM dumb buffers".to_string())?;
        let mut crtc = DrmModeCrtc {
            set_connectors_ptr: (&connector_id as *const u32) as u64,
            count_connectors: 1,
            crtc_id,
            fb_id: buffer_array[0].fb_id,
            mode_valid: 1,
            mode,
            ..Default::default()
        };
        if let Err(error) = drm_ioctl(fd, DRM_IOCTL_MODE_SETCRTC, &mut crtc) {
            for buffer in buffer_array {
                cleanup_drm_buffer(fd, buffer);
            }
            return Err(format!("SETCRTC: {error}"));
        }
        let info = FramebufferInfo {
            width,
            height,
            stride: buffer_array[0].pitch,
            bits_per_pixel: 32,
            red: Channel {
                offset: 16,
                length: 8,
            },
            green: Channel {
                offset: 8,
                length: 8,
            },
            blue: Channel {
                offset: 0,
                length: 8,
            },
        };
        // Buffer 0 is scanned out by SETCRTC; draw the first frame into the
        // back buffer 1.
        let back_ptr = buffer_array[1].ptr;
        let back_len = buffer_array[1].len;
        Ok(Self {
            ptr: back_ptr,
            len: back_len,
            drm: Some(DrmState {
                file,
                crtc_id,
                connector_id,
                mode,
                buffers: buffer_array,
                active: 0,
                page_flip: true,
                flip_seq: 0,
                width,
                height,
            }),
            info,
        })
    }

    /// Non-Linux stub: framebuffer output is unavailable.
    #[cfg(not(target_os = "linux"))]
    pub fn open_default() -> Result<Self, String> {
        Err("framebuffer output is only available on Linux".to_string())
    }

    pub fn info(&self) -> &FramebufferInfo {
        &self.info
    }

    /// Copy a rendered canvas to the visible framebuffer area.
    #[cfg(target_os = "linux")]
    pub fn blit(&mut self, canvas: &Canvas) -> Result<(), String> {
        self.blit_rgba_bytes(canvas.width(), canvas.height(), canvas.data())
    }

    /// Non-Linux stub.
    #[cfg(not(target_os = "linux"))]
    pub fn blit(&mut self, _canvas: &Canvas) -> Result<(), String> {
        Err("framebuffer output is only available on Linux".to_string())
    }

    /// Copy packed RGBA8 bytes for the full frame to the visible framebuffer.
    #[cfg(target_os = "linux")]
    pub fn blit_rgba_bytes(&mut self, width: u32, height: u32, data: &[u8]) -> Result<(), String> {
        self.blit_rgba_region(0, 0, width, height, data)
    }

    /// Copy one tightly packed RGBA8 region to `(x, y)` on the display. Both
    /// DRM page-flip buffers receive the region so either buffer can be scanned
    /// out after the next flip without a full-frame copy.
    #[cfg(target_os = "linux")]
    pub fn blit_rgba_region(
        &mut self,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        data: &[u8],
    ) -> Result<(), String> {
        let info = self.info;
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| "frame size overflow".to_string())?;
        if width == 0 || height == 0 {
            return Ok(());
        }
        if data.len() < expected {
            return Err("frame bytes are shorter than width * height * 4".to_string());
        }
        if x >= info.width || y >= info.height || width > info.width - x || height > info.height - y
        {
            return Err("blit region lies outside the framebuffer".to_string());
        }
        if self.drm.is_some() {
            // SAFETY: both DRM dumb buffers stay mapped for the lifetime of
            // `self.drm`; write_rgba_region checks every row against the
            // buffer length before writing.
            let Some(drm) = self.drm.as_ref() else {
                return Ok(());
            };
            for buffer in &drm.buffers {
                write_rgba_region(buffer.ptr, buffer.len, &info, x, y, width, height, data)?;
            }
            return Ok(());
        }
        // SAFETY: self.ptr/self.len describe the live fbdev mapping.
        write_rgba_region(self.ptr, self.len, &info, x, y, width, height, data)
    }

    /// Non-Linux stub for raw RGBA blits.
    #[cfg(not(target_os = "linux"))]
    pub fn blit_rgba_bytes(
        &mut self,
        _width: u32,
        _height: u32,
        _data: &[u8],
    ) -> Result<(), String> {
        Err("framebuffer output is only available on Linux".to_string())
    }

    /// Non-Linux stub for region blits.
    #[cfg(not(target_os = "linux"))]
    pub fn blit_rgba_region(
        &mut self,
        _x: u32,
        _y: u32,
        _width: u32,
        _height: u32,
        _data: &[u8],
    ) -> Result<(), String> {
        Err("framebuffer output is only available on Linux".to_string())
    }

    /// Fill the visible framebuffer with a solid color.
    #[cfg(target_os = "linux")]
    pub fn clear(&mut self, color: Color) {
        let info = self.info;
        let bytes_pp = info.bytes_per_pixel() as usize;
        let packed = pack_pixel(&info, color.r, color.g, color.b).to_le_bytes();
        // SAFETY: self.ptr points to `self.len` mapped writable bytes, valid
        // until Drop; each row write is bounds-checked before copying.
        let screen = unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) };
        for y in 0..info.height {
            let row = y as usize * info.stride as usize;
            for x in 0..info.width {
                let dst = row + x as usize * bytes_pp;
                if dst + bytes_pp <= screen.len() {
                    screen[dst..dst + bytes_pp].copy_from_slice(&packed[..bytes_pp]);
                }
            }
        }
    }

    /// Non-Linux stub.
    #[cfg(not(target_os = "linux"))]
    pub fn clear(&mut self, _color: Color) {}

    /// Flush pending writes so a scanout engine sees them promptly. On DRM
    /// this queues a page flip from the back buffer, waits for the vblank flip
    /// completion event, and swaps buffers. If page flips are unsupported it
    /// falls back to writing the scanout buffer and marking it dirty. On fbdev
    /// it calls msync.
    #[cfg(target_os = "linux")]
    pub fn flush(&mut self) {
        if self.drm.is_some() {
            self.flush_drm();
            return;
        }
        // SAFETY: self.ptr/self.len describe the live mapping owned by self.
        // msync on device memory may return EINVAL; that is harmless here.
        unsafe {
            let _ = libc::msync(self.ptr as *mut libc::c_void, self.len, libc::MS_SYNC);
        }
    }

    /// Non-Linux stub.
    #[cfg(not(target_os = "linux"))]
    pub fn flush(&mut self) {}

    #[cfg(target_os = "linux")]
    fn flush_drm(&mut self) {
        use std::os::unix::io::AsRawFd;
        let Some(drm) = self.drm.as_mut() else {
            return;
        };
        let fd = drm.file.as_raw_fd();
        if drm.page_flip {
            let back = 1 - drm.active;
            drm.flip_seq = drm.flip_seq.wrapping_add(1);
            let seq = drm.flip_seq;
            let mut flip = DrmModeCrtcPageFlip {
                crtc_id: drm.crtc_id,
                fb_id: drm.buffers[back].fb_id,
                flags: DRM_MODE_PAGE_FLIP_EVENT,
                reserved: 0,
                user_data: u64::from(seq),
            };
            let queued = drm_ioctl(fd, DRM_IOCTL_MODE_PAGE_FLIP, &mut flip).is_ok();
            if queued && wait_for_flip_event(fd, seq) {
                drm.active = back;
                let draw = 1 - drm.active;
                self.ptr = drm.buffers[draw].ptr;
                self.len = drm.buffers[draw].len;
                return;
            }
            // Page flip was refused or timed out. Make the freshly drawn
            // buffer the scanout buffer once, then stop using page flips.
            drm.page_flip = false;
            let mut crtc = DrmModeCrtc {
                set_connectors_ptr: (&drm.connector_id as *const u32) as u64,
                count_connectors: 1,
                crtc_id: drm.crtc_id,
                fb_id: drm.buffers[back].fb_id,
                mode_valid: 1,
                mode: drm.mode,
                ..Default::default()
            };
            if drm_ioctl(fd, DRM_IOCTL_MODE_SETCRTC, &mut crtc).is_ok() {
                drm.active = back;
                self.ptr = drm.buffers[back].ptr;
                self.len = drm.buffers[back].len;
            } else {
                // SETCRTC failed too: DIRTYFB below targets the old active
                // buffer, so future draws must go there as well.
                self.ptr = drm.buffers[drm.active].ptr;
                self.len = drm.buffers[drm.active].len;
            }
        }
        let active = drm.active;
        let mut clip = DrmClipRect {
            x1: 0,
            y1: 0,
            x2: drm.width.min(u32::from(u16::MAX)) as u16,
            y2: drm.height.min(u32::from(u16::MAX)) as u16,
        };
        let mut dirty = DrmModeFbDirtyCmd {
            fb_id: drm.buffers[active].fb_id,
            num_clips: 1,
            clips_ptr: (&mut clip as *mut DrmClipRect) as u64,
            ..Default::default()
        };
        let _ = drm_ioctl(fd, DRM_IOCTL_MODE_DIRTYFB, &mut dirty);
    }
}

#[cfg(target_os = "linux")]
impl Drop for Framebuffer {
    fn drop(&mut self) {
        if let Some(drm) = self.drm.take() {
            use std::os::unix::io::AsRawFd;
            let fd = drm.file.as_raw_fd();
            for buffer in drm.buffers {
                cleanup_drm_buffer(fd, buffer);
            }
        } else {
            // SAFETY: self.ptr/self.len are the exact mapping returned by
            // mmap and are unmapped exactly once when the owner is dropped.
            unsafe {
                let _ = libc::munmap(self.ptr as *mut libc::c_void, self.len);
            }
        }
    }
}

// Linux DRM/KMS UAPI structures and ioctl numbers (drm.h / drm_mode.h).
// Request numbers are encoded with the UAPI _IOWR('d', nr, type) layout so
// struct sizes always match the C ABI on the build target.
#[cfg(target_os = "linux")]
const DRM_IOCTL_MODE_GETRESOURCES: u8 = 0xA0;
#[cfg(target_os = "linux")]
const DRM_IOCTL_MODE_SETCRTC: u8 = 0xA2;
#[cfg(target_os = "linux")]
const DRM_IOCTL_MODE_GETENCODER: u8 = 0xA6;
#[cfg(target_os = "linux")]
const DRM_IOCTL_MODE_GETCONNECTOR: u8 = 0xA7;
#[cfg(target_os = "linux")]
const DRM_IOCTL_MODE_RMFB: u8 = 0xAF;
#[cfg(target_os = "linux")]
const DRM_IOCTL_MODE_PAGE_FLIP: u8 = 0xB0;
#[cfg(target_os = "linux")]
const DRM_IOCTL_MODE_DIRTYFB: u8 = 0xB1;
#[cfg(target_os = "linux")]
const DRM_MODE_PAGE_FLIP_EVENT: u32 = 1;
#[cfg(any(target_os = "linux", test))]
const DRM_EVENT_FLIP_COMPLETE: u32 = 0x02;
#[cfg(target_os = "linux")]
const DRM_IOCTL_MODE_CREATE_DUMB: u8 = 0xB2;
#[cfg(target_os = "linux")]
const DRM_IOCTL_MODE_MAP_DUMB: u8 = 0xB3;
#[cfg(target_os = "linux")]
const DRM_IOCTL_MODE_DESTROY_DUMB: u8 = 0xB4;
#[cfg(target_os = "linux")]
const DRM_IOCTL_MODE_ADDFB2: u8 = 0xB8;
#[cfg(target_os = "linux")]
const DRM_MODE_CONNECTED: u32 = 1;
#[cfg(target_os = "linux")]
const DRM_MODE_TYPE_PREFERRED: u32 = 1 << 3;
#[cfg(target_os = "linux")]
const DRM_FORMAT_XRGB8888: u32 = 0x3432_5258; // fourcc_code('X','R','2','4')

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeModeinfo {
    clock: u32,
    hdisplay: u16,
    hsync_start: u16,
    hsync_end: u16,
    htotal: u16,
    hskew: u16,
    vdisplay: u16,
    vsync_start: u16,
    vsync_end: u16,
    vtotal: u16,
    vscan: u16,
    vrefresh: u32,
    flags: u32,
    type_: u32,
    name: [u8; 32],
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeCardRes {
    fb_id_ptr: u64,
    crtc_id_ptr: u64,
    connector_id_ptr: u64,
    encoder_id_ptr: u64,
    count_fbs: u32,
    count_crtcs: u32,
    count_connectors: u32,
    count_encoders: u32,
    min_width: u32,
    max_width: u32,
    min_height: u32,
    max_height: u32,
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeCrtc {
    set_connectors_ptr: u64,
    count_connectors: u32,
    crtc_id: u32,
    fb_id: u32,
    x: u32,
    y: u32,
    gamma_size: u32,
    mode_valid: u32,
    mode: DrmModeModeinfo,
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeGetEncoder {
    encoder_id: u32,
    encoder_type: u32,
    crtc_id: u32,
    possible_crtcs: u32,
    possible_clones: u32,
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeGetConnector {
    encoders_ptr: u64,
    modes_ptr: u64,
    props_ptr: u64,
    prop_values_ptr: u64,
    count_modes: u32,
    count_props: u32,
    count_encoders: u32,
    encoder_id: u32,
    connector_id: u32,
    connector_type: u32,
    connector_type_id: u32,
    connection: u32,
    mm_width: u32,
    mm_height: u32,
    subpixel: u32,
    pad: u32,
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeCreateDumb {
    height: u32,
    width: u32,
    bpp: u32,
    flags: u32,
    handle: u32,
    pitch: u32,
    size: u64,
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeMapDumb {
    handle: u32,
    pad: u32,
    offset: u64,
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeFbCmd2 {
    fb_id: u32,
    width: u32,
    height: u32,
    pixel_format: u32,
    flags: u32,
    handles: [u32; 4],
    pitches: [u32; 4],
    offsets: [u32; 4],
    modifier: [u64; 4],
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmClipRect {
    x1: u16,
    y1: u16,
    x2: u16,
    y2: u16,
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeFbDirtyCmd {
    fb_id: u32,
    flags: u32,
    color: u32,
    num_clips: u32,
    clips_ptr: u64,
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeCrtcPageFlip {
    crtc_id: u32,
    fb_id: u32,
    flags: u32,
    reserved: u32,
    user_data: u64,
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DrmModeDestroyDumb {
    handle: u32,
}

/// Write a tightly packed RGBA8 region into a mapped framebuffer. Uses tight
/// row loops for the common 32-bit XRGB8888/XBGR8888 layouts and falls back to
/// the generic channel packer for other formats.
#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn write_rgba_region(
    ptr: *mut u8,
    len: usize,
    info: &FramebufferInfo,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    data: &[u8],
) -> Result<(), String> {
    let bytes_pp = info.bytes_per_pixel() as usize;
    let src_stride = width as usize * 4;
    let dst_x = x as usize * bytes_pp;
    if dst_x + width as usize * bytes_pp > info.stride as usize {
        return Err("blit region exceeds framebuffer stride".to_string());
    }
    // SAFETY: ptr/len describe a live writable mapping owned by Framebuffer.
    let screen = unsafe { std::slice::from_raw_parts_mut(ptr, len) };
    if info.bits_per_pixel == 32 {
        let layout = if info.red.length == 8
            && info.green.length == 8
            && info.blue.length == 8
            && info.red.offset == 16
            && info.green.offset == 8
            && info.blue.offset == 0
        {
            Some(true)
        } else if info.red.length == 8
            && info.green.length == 8
            && info.blue.length == 8
            && info.red.offset == 0
            && info.green.offset == 8
            && info.blue.offset == 16
        {
            Some(false)
        } else {
            None
        };
        if let Some(xrgb) = layout {
            let row_bytes = width as usize * 4;
            for row in 0..height {
                let src_row = row as usize * src_stride;
                let dst_row = (y + row) as usize * info.stride as usize + dst_x;
                if dst_row + row_bytes > screen.len() {
                    return Err("framebuffer write would exceed the mapped region".to_string());
                }
                let src = &data[src_row..src_row + row_bytes];
                let dst = &mut screen[dst_row..dst_row + row_bytes];
                let (src_pixels, _) = src.as_chunks::<4>();
                let (dst_pixels, _) = dst.as_chunks_mut::<4>();
                if xrgb {
                    for (s, d) in src_pixels.iter().zip(dst_pixels.iter_mut()) {
                        d[0] = s[2];
                        d[1] = s[1];
                        d[2] = s[0];
                        d[3] = 0;
                    }
                } else {
                    for (s, d) in src_pixels.iter().zip(dst_pixels.iter_mut()) {
                        d[0] = s[0];
                        d[1] = s[1];
                        d[2] = s[2];
                        d[3] = 0;
                    }
                }
            }
            return Ok(());
        }
    }
    for row in 0..height {
        let src_row = row as usize * src_stride;
        let dst_row = (y + row) as usize * info.stride as usize + dst_x;
        for col in 0..width {
            let s = src_row + col as usize * 4;
            let dst = dst_row + col as usize * bytes_pp;
            if dst + bytes_pp > screen.len() {
                return Err("framebuffer write would exceed the mapped region".to_string());
            }
            let packed = pack_pixel(info, data[s], data[s + 1], data[s + 2]);
            let bytes = packed.to_le_bytes();
            screen[dst..dst + bytes_pp].copy_from_slice(&bytes[..bytes_pp]);
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn drm_ioctl<T>(fd: i32, nr: u8, arg: &mut T) -> std::io::Result<()> {
    // _IOWR = direction 3, size in bits 16..29, type 'd' in 8..15, nr in 0..7.
    let request = (3u64 << 30)
        | ((std::mem::size_of::<T>() as u64) << 16)
        | ((u64::from(b'd')) << 8)
        | u64::from(nr);
    // SAFETY: fd is an open DRM device descriptor and arg points to a
    // writable repr(C) struct whose size is encoded in `request`. The kernel
    // reads and writes only that struct for the duration of the ioctl.
    let rc = unsafe { libc::ioctl(fd, request as _, arg as *mut T) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(target_os = "linux")]
fn create_drm_buffer(fd: i32, width: u32, height: u32) -> Result<DrmBuffer, String> {
    let mut dumb = DrmModeCreateDumb {
        height,
        width,
        bpp: 32,
        ..Default::default()
    };
    drm_ioctl(fd, DRM_IOCTL_MODE_CREATE_DUMB, &mut dumb)
        .map_err(|e| format!("CREATE_DUMB {width}x{height}: {e}"))?;
    if dumb.handle == 0 || dumb.pitch < width.saturating_mul(4) {
        cleanup_drm_handle(fd, dumb.handle);
        return Err(format!(
            "CREATE_DUMB returned handle={} pitch={}",
            dumb.handle, dumb.pitch
        ));
    }
    let len = match usize::try_from(dumb.size) {
        Ok(len) if len > 0 => len,
        Ok(_) => {
            cleanup_drm_handle(fd, dumb.handle);
            return Err("CREATE_DUMB returned a zero-length buffer".to_string());
        }
        Err(_) => {
            cleanup_drm_handle(fd, dumb.handle);
            return Err("DRM dumb buffer size does not fit in memory".to_string());
        }
    };
    let mut map = DrmModeMapDumb {
        handle: dumb.handle,
        ..Default::default()
    };
    if let Err(error) = drm_ioctl(fd, DRM_IOCTL_MODE_MAP_DUMB, &mut map) {
        cleanup_drm_handle(fd, dumb.handle);
        return Err(format!("MAP_DUMB: {error}"));
    }
    // SAFETY: fd is the open DRM card, len is the driver-reported dumb buffer
    // size, and map.offset is the fake offset from MAP_DUMB. The returned
    // mapping is checked against MAP_FAILED before use.
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd,
            map.offset as libc::off_t,
        )
    };
    if ptr.is_null() || ptr as isize == -1 {
        let error = std::io::Error::last_os_error();
        cleanup_drm_handle(fd, dumb.handle);
        return Err(format!("mmap DRM dumb buffer: {error}"));
    }
    let mut fb = DrmModeFbCmd2 {
        width,
        height,
        pixel_format: DRM_FORMAT_XRGB8888,
        handles: [dumb.handle, 0, 0, 0],
        pitches: [dumb.pitch, 0, 0, 0],
        ..Default::default()
    };
    if let Err(error) = drm_ioctl(fd, DRM_IOCTL_MODE_ADDFB2, &mut fb) {
        // SAFETY: ptr/len are the exact mapping created above.
        unsafe {
            let _ = libc::munmap(ptr, len);
        }
        cleanup_drm_handle(fd, dumb.handle);
        return Err(format!("ADDFB2: {error}"));
    }
    Ok(DrmBuffer {
        ptr: ptr.cast(),
        len,
        handle: dumb.handle,
        fb_id: fb.fb_id,
        pitch: dumb.pitch,
    })
}

#[cfg(target_os = "linux")]
fn cleanup_drm_handle(fd: i32, handle: u32) {
    if handle != 0 {
        let mut dumb = DrmModeDestroyDumb { handle };
        let _ = drm_ioctl(fd, DRM_IOCTL_MODE_DESTROY_DUMB, &mut dumb);
    }
}

#[cfg(target_os = "linux")]
fn cleanup_drm_buffer(fd: i32, buffer: DrmBuffer) {
    // SAFETY: buffer.ptr/buffer.len are the exact mapping returned by mmap and
    // are unmapped exactly once when this buffer is cleaned up.
    unsafe {
        let _ = libc::munmap(buffer.ptr as *mut libc::c_void, buffer.len);
    }
    if buffer.fb_id != 0 {
        let mut id = buffer.fb_id;
        let _ = drm_ioctl(fd, DRM_IOCTL_MODE_RMFB, &mut id);
    }
    cleanup_drm_handle(fd, buffer.handle);
}

/// Parse one or more DRM events read from the card node and return true when
/// a complete `DRM_EVENT_FLIP_COMPLETE` event carries `expected_seq` (or a
/// zero cookie from older drivers). A truncated or unrelated event returns
/// false so the caller keeps waiting within its deadline.
#[cfg(any(target_os = "linux", test))]
fn drm_flip_event_matches(buffer: &[u8], expected_seq: u32) -> bool {
    let n = buffer.len();
    let mut offset = 0usize;
    while offset + 8 <= n {
        let event_type = u32::from_le_bytes([
            buffer[offset],
            buffer[offset + 1],
            buffer[offset + 2],
            buffer[offset + 3],
        ]);
        let length = u32::from_le_bytes([
            buffer[offset + 4],
            buffer[offset + 5],
            buffer[offset + 6],
            buffer[offset + 7],
        ]) as usize;
        if length < 8 || offset + length > n {
            return false;
        }
        if event_type == DRM_EVENT_FLIP_COMPLETE {
            if length < 16 {
                return false;
            }
            // struct drm_event_vblank { struct drm_event base; __u64
            // user_data; __u32 tv_sec; __u32 tv_usec; __u32 sequence; }:
            // user_data is the first field after the 8-byte base header.
            let user_data = u64::from_le_bytes([
                buffer[offset + 8],
                buffer[offset + 9],
                buffer[offset + 10],
                buffer[offset + 11],
                buffer[offset + 12],
                buffer[offset + 13],
                buffer[offset + 14],
                buffer[offset + 15],
            ]);
            if user_data == u64::from(expected_seq) || user_data == 0 {
                return true;
            }
        }
        offset += length;
    }
    false
}

/// Wait for the DRM page-flip completion event (`DRM_EVENT_FLIP_COMPLETE`).
/// Returns false on timeout, read error, or an unrelated event.
#[cfg(target_os = "linux")]
fn wait_for_flip_event(fd: i32, expected_seq: u32) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return false;
        }
        let timeout_ms = remaining.as_millis().clamp(1, i32::MAX as u128) as i32;
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: pfd points to one initialized pollfd and timeout_ms is a
        // valid millisecond timeout. poll only writes revents in that struct.
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return false;
        }
        if rc == 0 {
            return false;
        }
        if (pfd.revents & libc::POLLIN) == 0 {
            return false;
        }
        let mut buffer = [0u8; 512];
        // SAFETY: fd is an open DRM device with POLLIN, buffer is writable for
        // its full length, and read only writes up to that length.
        let n = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
        if n < 8 {
            if n < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
            }
            return false;
        }
        let n = n as usize;
        if drm_flip_event_matches(&buffer[..n], expected_seq) {
            return true;
        }
        // Partial event or unrelated event: keep waiting until the deadline.
    }
}

// Linux fbdev ABI structures from <linux/fb.h>. Field order and types match
// the x86_64 kernel ABI used by RustyOS M0.
#[cfg(target_os = "linux")]
const FBIOGET_VSCREENINFO: u64 = 0x4600;
#[cfg(target_os = "linux")]
const FBIOGET_FSCREENINFO: u64 = 0x4602;

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy)]
struct FbBitfield {
    offset: u32,
    length: u32,
    msb_right: u32,
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy)]
struct FbVarScreeninfo {
    xres: u32,
    yres: u32,
    xres_virtual: u32,
    yres_virtual: u32,
    xoffset: u32,
    yoffset: u32,
    bits_per_pixel: u32,
    grayscale: u32,
    red: FbBitfield,
    green: FbBitfield,
    blue: FbBitfield,
    transp: FbBitfield,
    nonstd: u32,
    activate: u32,
    height: u32,
    width: u32,
    accel_flags: u32,
    pixclock: u32,
    left_margin: u32,
    right_margin: u32,
    upper_margin: u32,
    lower_margin: u32,
    hsync_len: u32,
    vsync_len: u32,
    sync: u32,
    vmode: u32,
    rotate: u32,
    colorspace: u32,
    reserved: [u32; 4],
}

#[cfg(target_os = "linux")]
#[repr(C)]
#[derive(Clone, Copy)]
struct FbFixScreeninfo {
    id: [u8; 16],
    smem_start: usize,
    smem_len: u32,
    type_: u32,
    type_aux: u32,
    visual: u32,
    xpanstep: u16,
    ypanstep: u16,
    ywrapstep: u16,
    _pad: u16,
    line_length: u32,
    mmio_start: usize,
    mmio_len: u32,
    accel: u32,
    capabilities: u16,
    reserved: [u16; 2],
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xrgb8888() -> FramebufferInfo {
        FramebufferInfo {
            width: 1280,
            height: 800,
            stride: 5120,
            bits_per_pixel: 32,
            red: Channel {
                offset: 16,
                length: 8,
            },
            green: Channel {
                offset: 8,
                length: 8,
            },
            blue: Channel {
                offset: 0,
                length: 8,
            },
        }
    }

    #[test]
    fn xrgb_pixel_packs_in_expected_order() {
        let info = xrgb8888();
        let packed = pack_pixel(&info, 0x12, 0x34, 0x56);
        assert_eq!(packed, 0x0012_3456);
    }

    #[test]
    fn rgb565_pixel_scales_channels() {
        let info = FramebufferInfo {
            width: 640,
            height: 480,
            stride: 1280,
            bits_per_pixel: 16,
            red: Channel {
                offset: 11,
                length: 5,
            },
            green: Channel {
                offset: 5,
                length: 6,
            },
            blue: Channel {
                offset: 0,
                length: 5,
            },
        };
        assert_eq!(pack_pixel(&info, 255, 255, 255), 0xFFFF);
        assert_eq!(pack_pixel(&info, 0, 0, 0), 0);
        let green = pack_pixel(&info, 0, 255, 0);
        assert_eq!(green, 0x07E0);
    }

    #[test]
    fn bgr24_layout_is_supported() {
        let info = FramebufferInfo {
            width: 10,
            height: 10,
            stride: 30,
            bits_per_pixel: 24,
            red: Channel {
                offset: 0,
                length: 8,
            },
            green: Channel {
                offset: 8,
                length: 8,
            },
            blue: Channel {
                offset: 16,
                length: 8,
            },
        };
        assert_eq!(pack_pixel(&info, 0xAB, 0xCD, 0xEF), 0xEFCDAB);
    }

    #[test]
    fn zero_length_channel_is_ignored() {
        let info = FramebufferInfo {
            width: 1,
            height: 1,
            stride: 4,
            bits_per_pixel: 32,
            red: Channel {
                offset: 16,
                length: 8,
            },
            green: Channel {
                offset: 8,
                length: 8,
            },
            blue: Channel {
                offset: 0,
                length: 0,
            },
        };
        assert_eq!(pack_pixel(&info, 0x12, 0x34, 0xFF), 0x0012_3400);
    }

    #[test]
    fn page_flip_event_uses_drm_vblank_layout() {
        let mut event = [0u8; 32];
        event[0..4].copy_from_slice(&DRM_EVENT_FLIP_COMPLETE.to_le_bytes());
        event[4..8].copy_from_slice(&32u32.to_le_bytes());
        event[8..16].copy_from_slice(&7u64.to_le_bytes());
        assert!(drm_flip_event_matches(&event, 7));
        assert!(!drm_flip_event_matches(&event, 8));
        // An unrelated event followed by the matching flip event works.
        let mut combined = [0u8; 40];
        combined[0..4].copy_from_slice(&1u32.to_le_bytes());
        combined[4..8].copy_from_slice(&8u32.to_le_bytes());
        combined[8..40].copy_from_slice(&event);
        assert!(drm_flip_event_matches(&combined, 7));
        // Truncated events are ignored instead of matching by accident.
        assert!(!drm_flip_event_matches(&event[..12], 7));
        event[8..16].copy_from_slice(&0u64.to_le_bytes());
        assert!(drm_flip_event_matches(&event, 7));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn stub_reports_unavailable_on_non_linux() {
        assert!(Framebuffer::open_default().is_err());
    }
}
