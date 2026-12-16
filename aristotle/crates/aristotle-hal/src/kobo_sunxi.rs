// SPDX-License-Identifier: AGPL-3.0-or-later
//! Allwinner Sunxi + ION framebuffer backend for Kobo mark-8 devices
//! (Sage, Elipsa).
//!
//! Mark-8 Kobos use Allwinner's B300 display driver (`/dev/disp`) with an
//! 8-bit grayscale buffer allocated from `/dev/ion` rather than `/dev/fb0`'s
//! own `mxcfb` ioctls. The ABI structs and constants follow Plato's
//! `framebuffer/{kobo2.rs,sunxi_sys.rs,ion_sys.rs}`.

use std::fs::{File, OpenOptions};
use std::io;
use std::mem::ManuallyDrop;
use std::os::fd::AsRawFd;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, Ordering};

use aristotle_screen::model::KoboModel;

use crate::framebuffer::{
    ioctl, FixScreenInfo, Geometry, Rect, VarScreenInfo, Waveform, FBIOGET_FSCREENINFO,
    FBIOGET_VSCREENINFO,
};

const MEM_ALIGN: usize = 4096;

/// Linux `_IOWR(magic, nr, size)` ioctl request number.
const fn iowr(magic: u8, nr: u8, size: usize) -> libc::c_ulong {
    (3 << 30)
        | ((size as libc::c_ulong) << 16)
        | ((magic as libc::c_ulong) << 8)
        | nr as libc::c_ulong
}

const ION_MAGIC: u8 = b'I';
const ION_HEAP_MASK_CARVEOUT: libc::c_uint = 4;

const DISP_EINK_UPDATE2: libc::c_ulong = 0x0406;
const DISP_EINK_WAIT_FRAME_SYNC_COMPLETE: libc::c_ulong = 0x4014;

const LAYER_MODE_BUFFER: libc::c_int = 0;
const DISP_FORMAT_8BIT_GRAY: libc::c_int = 0x50;
const DISP_GBR_F: libc::c_int = 0x200;
const DISP_BF_NORMAL: libc::c_int = 0;
const DISP_SCAN_PROGRESSIVE: libc::c_int = 0;
const DISP_EOTF_GAMMA22: libc::c_int = 0x004;

const EINK_INIT_MODE: u32 = 0x01;
const EINK_DU_MODE: u32 = 0x02;
const EINK_GC16_MODE: u32 = 0x04;
const EINK_A2_MODE: u32 = 0x10;
const EINK_GL16_MODE: u32 = 0x20;
const EINK_GLR16_MODE: u32 = 0x40;
const EINK_GLD16_MODE: u32 = 0x80;
const EINK_GCK16_MODE: u32 = 0x90;
const EINK_GLK16_MODE: u32 = 0x94;
const EINK_AUTO_MODE: u32 = 0x0000_8000;

const EINK_MONOCHROME: u32 = 0x0040_0000;
const EINK_REGAL_MODE: u32 = 0x0008_0000;
const EINK_NO_MERGE: u32 = 0x8000_0000;
const EINK_PARTIAL_MODE: u32 = 0x0400;

type IonUserHandle = libc::c_int;

#[repr(C)]
struct IonAllocationData {
    len: libc::size_t,
    align: libc::size_t,
    heap_id_mask: libc::c_uint,
    flags: libc::c_uint,
    handle: IonUserHandle,
}

#[repr(C)]
struct IonHandleData {
    handle: IonUserHandle,
}

#[repr(C)]
struct IonFdData {
    handle: IonUserHandle,
    fd: libc::c_int,
}

const ION_IOC_ALLOC: libc::c_ulong = iowr(ION_MAGIC, 0, std::mem::size_of::<IonAllocationData>());
const ION_IOC_FREE: libc::c_ulong = iowr(ION_MAGIC, 1, std::mem::size_of::<IonHandleData>());
const ION_IOC_MAP: libc::c_ulong = iowr(ION_MAGIC, 2, std::mem::size_of::<IonFdData>());

#[repr(C)]
#[derive(Debug)]
struct AreaInfo {
    x_top: libc::c_uint,
    y_top: libc::c_uint,
    x_bottom: libc::c_uint,
    y_bottom: libc::c_uint,
}

#[repr(C)]
#[derive(Debug)]
struct DispRect {
    x: libc::c_int,
    y: libc::c_int,
    width: libc::c_uint,
    height: libc::c_uint,
}

#[repr(C)]
struct DispRect64 {
    x: libc::c_longlong,
    y: libc::c_longlong,
    width: libc::c_longlong,
    height: libc::c_longlong,
}

#[repr(C)]
#[derive(Debug)]
struct DispRectsz {
    width: libc::c_uint,
    height: libc::c_uint,
}

#[repr(C)]
struct DispAtwInfo {
    used: bool,
    mode: libc::c_int,
    b_row: libc::c_uint,
    b_col: libc::c_uint,
    colf_fd: libc::c_int,
}

#[repr(C)]
struct DispFbInfo2 {
    fd: libc::c_int,
    y8_fd: libc::c_int,
    size: [DispRectsz; 3],
    align: [libc::c_uint; 3],
    format: libc::c_int,
    color_space: libc::c_int,
    trd_right_fd: libc::c_int,
    pre_multiply: bool,
    crop: DispRect64,
    flags: libc::c_int,
    scan: libc::c_int,
    eotf: libc::c_int,
    depth: libc::c_int,
    fbd_en: libc::c_uint,
    metadata_fd: libc::c_int,
    metadata_size: libc::c_uint,
    metadata_flag: libc::c_uint,
}

#[repr(C)]
union ColorFb {
    color: libc::c_uint,
    fb: ManuallyDrop<DispFbInfo2>,
}

#[repr(C)]
struct DispLayerInfo2 {
    mode: libc::c_int,
    zorder: libc::c_uchar,
    alpha_mode: libc::c_uchar,
    alpha_value: libc::c_uchar,
    screen_win: DispRect,
    b_trd_out: bool,
    out_trd_mode: libc::c_int,
    color_fb: ColorFb,
    id: libc::c_uint,
    atw: DispAtwInfo,
}

#[repr(C)]
struct DispLayerConfig2 {
    info: DispLayerInfo2,
    enable: bool,
    channel: libc::c_uint,
    layer_id: libc::c_uint,
}

#[repr(C)]
struct SunxiDispEinkUpdate2 {
    area: *const AreaInfo,
    layer_num: libc::c_ulong,
    update_mode: libc::c_ulong,
    lyr_cfg2: *const DispLayerConfig2,
    frame_id: *mut libc::c_uint,
    rotate: *const u32,
    cfa_use: libc::c_ulong,
}

#[repr(C)]
struct SunxiDispEinkWaitFrameSyncComplete {
    frame_id: u32,
}

#[inline]
const fn align_up(value: usize, align: usize) -> usize {
    let mask = align - 1;
    (value + mask) & !mask
}

/// Map an app [`Waveform`] and update flags to Sunxi `update_mode` bitmask.
pub(crate) fn sunxi_update_mode(waveform: Waveform, full: bool, inverted: bool) -> u32 {
    let mut mode = match waveform.0 {
        0 => EINK_INIT_MODE,
        1 => EINK_DU_MODE,
        2 => EINK_GC16_MODE,
        3 => EINK_GL16_MODE,
        4 => EINK_GLR16_MODE,
        5 => EINK_GLD16_MODE,
        6 => EINK_A2_MODE,
        8 => EINK_GCK16_MODE,
        9 => EINK_GLK16_MODE,
        257 => EINK_AUTO_MODE,
        _ => EINK_GL16_MODE,
    };
    if inverted {
        if mode == EINK_GL16_MODE || mode == EINK_GLR16_MODE {
            mode = EINK_GLK16_MODE;
        } else if mode == EINK_GC16_MODE {
            mode = EINK_GCK16_MODE;
        }
    }
    let mut flags = 0u32;
    if !full && mode != EINK_AUTO_MODE {
        flags |= EINK_PARTIAL_MODE;
    }
    if mode == EINK_A2_MODE {
        flags |= EINK_MONOCHROME;
    }
    if full {
        flags |= EINK_NO_MERGE;
    }
    if mode == EINK_GLR16_MODE || mode == EINK_GLD16_MODE {
        flags |= EINK_REGAL_MODE;
    }
    mode | flags
}

/// Owned Allwinner Sunxi + ION framebuffer context.
///
/// Shared via `Arc<SunxiContext>` between `Framebuffer`, `Updater`, and
/// `UpdateWaiter`. Pixel writes happen exclusively through `Framebuffer`
/// (which is `!Send`), while `send_update` and `wait_for_update` only issue
/// read-only ioctls on `/dev/disp` using the immutable `layer` descriptor.
pub(crate) struct SunxiContext {
    ion: File,
    display: File,
    fd_data: IonFdData,
    layer: DispLayerConfig2,
    frame: NonNull<u8>,
    alloc_size: usize,
    rotate_deg: u32,
    next_frame_id: AtomicU32,
}

// SAFETY: `frame` is only written by `Framebuffer` (which is `!Send`);
// `Updater` and `UpdateWaiter` only call `send_update` and `wait_for_update`,
// which issue thread-safe ioctls on `display` referencing immutable `layer`.
unsafe impl Send for SunxiContext {}
// SAFETY: same as `Send` — no mutable aliasing of `frame` or `layer` across threads.
unsafe impl Sync for SunxiContext {}

impl SunxiContext {
    /// Open `/dev/fb0` (for initial resolution), allocate an 8 bpp ION buffer,
    /// mmap it, and open `/dev/disp`.
    pub fn open(fb_path: &str, model: KoboModel) -> io::Result<(Self, Geometry, String)> {
        let fb = OpenOptions::new().read(true).open(fb_path)?;
        let mut var = VarScreenInfo::default();
        ioctl(&fb, FBIOGET_VSCREENINFO, &mut var)?;
        // SAFETY: plain-old-data struct; all-zero is a valid bit pattern.
        let mut fix: FixScreenInfo = unsafe { std::mem::zeroed() };
        ioctl(&fb, FBIOGET_FSCREENINFO, &mut fix)?;

        let expected = model.geometry();
        let (xres, yres) = if var.xres > 0 && var.yres > 0 {
            (var.xres.min(var.yres), var.xres.max(var.yres))
        } else {
            (expected.width, expected.height)
        };
        let frame_size = (xres as usize).checked_mul(yres as usize).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Sunxi framebuffer size overflow",
            )
        })?;
        let alloc_size = align_up(frame_size, MEM_ALIGN);

        let ion = OpenOptions::new().read(true).write(true).open("/dev/ion")?;
        let mut alloc = IonAllocationData {
            len: alloc_size,
            align: MEM_ALIGN,
            heap_id_mask: ION_HEAP_MASK_CARVEOUT,
            flags: 0,
            handle: 0,
        };
        ioctl(&ion, ION_IOC_ALLOC, &mut alloc)?;

        let mut fd_data = IonFdData {
            handle: alloc.handle,
            fd: -1,
        };
        if let Err(err) = ioctl(&ion, ION_IOC_MAP, &mut fd_data) {
            let mut free = IonHandleData {
                handle: alloc.handle,
            };
            let _ = ioctl(&ion, ION_IOC_FREE, &mut free);
            return Err(err);
        }

        // SAFETY: mapping the freshly allocated ION dma-buf fd of length `alloc_size`.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                alloc_size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd_data.fd,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            let err = io::Error::last_os_error();
            // SAFETY: `fd_data.fd` is a valid open fd returned by `ION_IOC_MAP`.
            unsafe { libc::close(fd_data.fd) };
            let mut free = IonHandleData {
                handle: fd_data.handle,
            };
            let _ = ioctl(&ion, ION_IOC_FREE, &mut free);
            return Err(err);
        }

        let display = match OpenOptions::new().read(true).write(true).open("/dev/disp") {
            Ok(file) => file,
            Err(err) => {
                // SAFETY: unmapping the region mapped just above before closing the fd.
                unsafe {
                    libc::munmap(ptr, alloc_size);
                    libc::close(fd_data.fd);
                }
                let mut free = IonHandleData {
                    handle: fd_data.handle,
                };
                let _ = ioctl(&ion, ION_IOC_FREE, &mut free);
                return Err(err);
            }
        };

        let layer = DispLayerConfig2 {
            info: DispLayerInfo2 {
                mode: LAYER_MODE_BUFFER,
                zorder: 0,
                alpha_mode: 1,
                alpha_value: 0xFF,
                screen_win: DispRect {
                    x: 0,
                    y: 0,
                    width: xres,
                    height: yres,
                },
                b_trd_out: false,
                out_trd_mode: 0,
                color_fb: ColorFb {
                    fb: ManuallyDrop::new(DispFbInfo2 {
                        fd: 0,
                        y8_fd: fd_data.fd,
                        size: [
                            DispRectsz {
                                width: xres,
                                height: yres,
                            },
                            DispRectsz {
                                width: 0,
                                height: 0,
                            },
                            DispRectsz {
                                width: 0,
                                height: 0,
                            },
                        ],
                        align: [0; 3],
                        format: DISP_FORMAT_8BIT_GRAY,
                        color_space: DISP_GBR_F,
                        trd_right_fd: 0,
                        pre_multiply: true,
                        crop: DispRect64 {
                            x: 0,
                            y: 0,
                            width: (xres as libc::c_longlong) << 32,
                            height: (yres as libc::c_longlong) << 32,
                        },
                        flags: DISP_BF_NORMAL,
                        scan: DISP_SCAN_PROGRESSIVE,
                        eotf: DISP_EOTF_GAMMA22,
                        depth: 0,
                        fbd_en: 0,
                        metadata_fd: 0,
                        metadata_size: 0,
                        metadata_flag: 0,
                    }),
                },
                id: 0,
                atw: DispAtwInfo {
                    used: false,
                    mode: 0,
                    b_row: 0,
                    b_col: 0,
                    colf_fd: 0,
                },
            },
            enable: true,
            channel: 0,
            layer_id: 1,
        };

        let geometry = Geometry {
            width: xres,
            height: yres,
            stride: xres,
            bits_per_pixel: 8,
            x_offset: 0,
            y_offset: 0,
            rotate: var.rotate,
        };
        let id_len = fix.id.iter().position(|&b| b == 0).unwrap_or(fix.id.len());
        let id = String::from_utf8_lossy(&fix.id[..id_len]).into_owned();
        let ctx = Self {
            ion,
            display,
            fd_data,
            layer,
            frame: NonNull::new(ptr.cast()).expect("mmap returned null"),
            alloc_size,
            rotate_deg: (var.rotate % 4) * 90,
            next_frame_id: AtomicU32::new(1),
        };
        Ok((ctx, geometry, id))
    }

    /// Raw pointer to the mapped 8-bit grayscale ION buffer.
    pub fn frame_ptr(&self) -> NonNull<u8> {
        self.frame
    }

    /// Length of the mapped ION buffer in bytes.
    pub fn alloc_size(&self) -> usize {
        self.alloc_size
    }

    /// Submit a Sunxi e-ink update for `rect` and return its `frame_id`.
    pub fn send_update(
        &self,
        rect: Rect,
        waveform: Waveform,
        full: bool,
        inverted: bool,
    ) -> io::Result<u32> {
        let area = AreaInfo {
            x_top: rect.left,
            y_top: rect.top,
            x_bottom: rect.left.saturating_add(rect.width).saturating_sub(1),
            y_bottom: rect.top.saturating_add(rect.height).saturating_sub(1),
        };
        let mut frame_id = self.next_frame_id.fetch_add(1, Ordering::Relaxed).max(1);
        let rotate = self.rotate_deg;
        let mut update = SunxiDispEinkUpdate2 {
            area: &area,
            layer_num: 1,
            update_mode: sunxi_update_mode(waveform, full, inverted) as libc::c_ulong,
            lyr_cfg2: &self.layer,
            frame_id: &mut frame_id,
            rotate: &rotate,
            cfa_use: 0,
        };
        ioctl(&self.display, DISP_EINK_UPDATE2, &mut update)?;
        Ok(frame_id)
    }

    /// Wait for `frame_id` to complete on `/dev/disp`.
    pub fn wait_for_update(&self, frame_id: u32) -> io::Result<()> {
        let mut data = SunxiDispEinkWaitFrameSyncComplete { frame_id };
        // SAFETY: `data` is a valid #[repr(C)] `SunxiDispEinkWaitFrameSyncComplete`
        // and `self.display` is an open `/dev/disp` descriptor.
        let rc = unsafe {
            libc::ioctl(
                self.display.as_raw_fd(),
                DISP_EINK_WAIT_FRAME_SYNC_COMPLETE as _,
                &mut data,
            )
        };
        if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

impl Drop for SunxiContext {
    fn drop(&mut self) {
        // SAFETY: unmapping the exact ION region mapped in `open`, closing its
        // dma-buf fd, and freeing the ION handle on `self.ion`.
        unsafe {
            libc::munmap(self.frame.as_ptr().cast(), self.alloc_size);
            libc::close(self.fd_data.fd);
        }
        let mut free = IonHandleData {
            handle: self.fd_data.handle,
        };
        let _ = ioctl(&self.ion, ION_IOC_FREE, &mut free);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sunxi_update_modes_match_plato_flags() {
        assert_eq!(
            sunxi_update_mode(Waveform::GC16, true, false),
            EINK_GC16_MODE | EINK_NO_MERGE
        );
        assert_eq!(
            sunxi_update_mode(Waveform::GLR16, false, false),
            EINK_GLR16_MODE | EINK_PARTIAL_MODE | EINK_REGAL_MODE
        );
        assert_eq!(
            sunxi_update_mode(Waveform::A2, false, false),
            EINK_A2_MODE | EINK_PARTIAL_MODE | EINK_MONOCHROME
        );
        assert_eq!(
            sunxi_update_mode(Waveform::GC16, true, true),
            EINK_GCK16_MODE | EINK_NO_MERGE
        );
        assert_eq!(
            sunxi_update_mode(Waveform::GL16, false, true),
            EINK_GLK16_MODE | EINK_PARTIAL_MODE
        );
        assert_eq!(
            sunxi_update_mode(Waveform::AUTO, false, false),
            EINK_AUTO_MODE
        );
    }

    #[test]
    fn sunxi_align_up_rounds_to_page_boundary() {
        assert_eq!(align_up(0, 4096), 0);
        assert_eq!(align_up(1, 4096), 4096);
        assert_eq!(align_up(4096, 4096), 4096);
        assert_eq!(align_up(1440 * 1920, 4096), 2_764_800);
    }
}
