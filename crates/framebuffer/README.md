# framebuffer

Linux display FFI backend for the splash, reference frame, and interactive
software desktop. It prefers DRM/KMS (`/dev/dri/card0`): it picks a connected
connector and preferred mode, creates a 32-bit XRGB8888 dumb buffer, sets the
CRTC with `DRM_IOCTL_MODE_SETCRTC`, marks full-screen damage on flush, and
maps the buffer for direct CPU rendering. If DRM setup fails it falls back to
fbdev (`/dev/fb0`), which handles 16, 24, and 32 bpp using the kernel's
channel bitfields. This crate is one of the three marked hardware/kernel FFI
crates that allow `unsafe` (with `rustyos-linux-input` and `rustyos-sys`);
every unsafe block has a `// SAFETY:` comment.

Owner: RustyOS platform team (M0: lead systems engineer).
