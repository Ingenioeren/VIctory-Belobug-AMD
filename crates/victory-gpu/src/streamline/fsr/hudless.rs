//! Dedicated Series S colour snapshots, adapted from RAZDA4A-XEN
//! 453597e7b8193037bbd0a0fa1bdae64db89e3a8f (GPL-3.0-or-later).
//! A slot is reused only after the SDK has finished earlier presents;
//! three slots alone are not a completion guarantee.

use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const SLOTS: usize = 3;

pub(super) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_FSR_HUDLESS_RING").is_some_and(|v| v == "1"))
}

struct Slot {
    texture: ID3D12Resource,
    state: D3D12_RESOURCE_STATES,
    used: bool,
}

#[derive(Default)]
pub(super) struct Ring {
    slots: Vec<Slot>,
    size: [u32; 2],
    next: usize,
}

impl Drop for Ring {
    fn drop(&mut self) {
        for slot in self.slots.drain(..) {
            crate::host::retire_resource(slot.texture);
        }
    }
}

/// Exact CopyResource compatibility with the dedicated RGBA8 texture.
fn compatible(desc: &D3D12_RESOURCE_DESC, size: [u32; 2]) -> bool {
    size.into_iter().all(|v| v > 0)
        && desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && desc.Width == u64::from(size[0])
        && desc.Height == size[1]
        && desc.DepthOrArraySize == 1
        && desc.MipLevels == 1
        && desc.SampleDesc.Count == 1
        && desc.SampleDesc.Quality == 0
        && matches!(desc.Format.0, 27..=32)
}

impl Ring {
    pub(super) fn capture(
        &mut self,
        device: &ID3D12Device,
        copy: &crate::host::HostList,
        source: &ID3D12Resource,
        source_state: D3D12_RESOURCE_STATES,
        size: [u32; 2],
        mut wait: impl FnMut() -> bool,
    ) -> Option<(ID3D12Resource, u32)> {
        // SAFETY: the source is held by the caller and then the host list.
        if !compatible(&unsafe { source.GetDesc() }, size) {
            once!(
                warn,
                "FSR 3 HUD-less ring: base plane is not a plain display-sized RGBA8 texture; no snapshot given"
            );
            return None;
        }
        let resize = self.size != size;
        let reuse = self.slots.get(self.next).is_some_and(|slot| slot.used);
        if (!self.slots.is_empty() && resize || reuse) && !wait() {
            // Leave the old resources and cursor intact on failure.
            return None;
        }
        if self.slots.is_empty() || resize {
            let mut slots = Vec::with_capacity(SLOTS);
            for _ in 0..SLOTS {
                let texture = super::super::texture(
                    device,
                    size,
                    DXGI_FORMAT_R8G8B8A8_UNORM,
                    D3D12_RESOURCE_FLAG_NONE,
                    D3D12_RESOURCE_STATE_COPY_DEST.0 as u32,
                );
                let texture = match texture {
                    Ok(texture) => texture,
                    Err(error) => {
                        once!(warn, %error, "FSR 3 HUD-less ring: allocation failed; no snapshot given");
                        return None;
                    }
                };
                slots.push(Slot {
                    texture,
                    state: D3D12_RESOURCE_STATE_COPY_DEST,
                    used: false,
                });
            }
            for old in self.slots.drain(..) {
                crate::host::retire_resource(old.texture);
            }
            self.slots = slots;
            self.size = size;
            self.next = 0;
            tracing::info!(
                ?size,
                slots = SLOTS,
                "FSR 3 HUD-less ring: retained RGBA8 snapshots ready"
            );
        }
        let slot = &mut self.slots[self.next];
        let mut pre = Vec::with_capacity(2);
        if source_state != D3D12_RESOURCE_STATE_COPY_SOURCE {
            pre.push(crate::host::transition(
                source,
                source_state,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            ));
        }
        if slot.state != D3D12_RESOURCE_STATE_COPY_DEST {
            pre.push(crate::host::transition(
                &slot.texture,
                slot.state,
                D3D12_RESOURCE_STATE_COPY_DEST,
            ));
        }
        // SAFETY: an open list, distinct live resources of compatible size
        // and format, and the matching before/after resource states.
        unsafe {
            if !pre.is_empty() {
                copy.list.ResourceBarrier(&pre);
            }
            copy.list.CopyResource(&slot.texture, source);
            let mut post = vec![crate::host::transition(
                &slot.texture,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            )];
            if source_state != D3D12_RESOURCE_STATE_COPY_SOURCE {
                post.push(crate::host::transition(
                    source,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    source_state,
                ));
            }
            copy.list.ResourceBarrier(&post);
        }
        slot.state = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        slot.used = true;
        copy.keep(source);
        copy.keep(&slot.texture);
        let result = (slot.texture.clone(), slot.state.0 as u32);
        self.next = (self.next + 1) % SLOTS;
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_requires_exact_shape_and_rgba8_family() {
        let good = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 960,
            Height: 540,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        };
        assert!(compatible(&good, [960, 540]));
        assert!(!compatible(&good, [1920, 1080]));
        assert!(!compatible(&good, [0, 540]));
        for format in [
            DXGI_FORMAT_R8G8B8A8_TYPELESS,
            DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
        ] {
            assert!(compatible(
                &D3D12_RESOURCE_DESC {
                    Format: format,
                    ..good
                },
                [960, 540]
            ));
        }
        for bad in [
            D3D12_RESOURCE_DESC {
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                ..good
            },
            D3D12_RESOURCE_DESC {
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                ..good
            },
            D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D,
                ..good
            },
            D3D12_RESOURCE_DESC {
                DepthOrArraySize: 2,
                ..good
            },
            D3D12_RESOURCE_DESC {
                MipLevels: 2,
                ..good
            },
            D3D12_RESOURCE_DESC {
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 4,
                    Quality: 0,
                },
                ..good
            },
            D3D12_RESOURCE_DESC {
                Width: (1 << 32) + 960,
                ..good
            },
        ] {
            assert!(!compatible(&bad, [960, 540]));
        }
    }

    /// Real copy/readback and state round trips, without the title or SDK.
    /// The fake SDK wait additionally tests failed-wait cursor preservation.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn gpu_ring_copies_pixels_and_waits_before_reuse_and_resize() {
        use windows::core::Interface;

        let host = crate::host::host().expect("a D3D12 device for the copy test");
        let device = &host.device;
        let source = super::super::super::texture(
            device,
            [4, 4],
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            D3D12_RESOURCE_STATE_RENDER_TARGET.0 as u32,
        )
        .unwrap();
        // SAFETY: a CPU descriptor for this live render target.
        let heap: ID3D12DescriptorHeap = unsafe {
            device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: 1,
                    ..Default::default()
                })
                .unwrap()
        };
        let rtv = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
        unsafe { device.CreateRenderTargetView(&source, None, rtv) };
        let mut ring = Ring::default();
        let mut ids = Vec::new();
        let mut waits = 0;
        for i in 0..7 {
            let copy = host.new_list().unwrap();
            let color = if i % 2 == 0 {
                [1.0, 0.0, 0.0, 1.0]
            } else {
                [0.0, 1.0, 0.0, 1.0]
            };
            unsafe { copy.list.ClearRenderTargetView(rtv, &color, None) };
            if i >= SLOTS {
                let next = ring.next;
                let rejected = ring.capture(
                    device,
                    &copy,
                    &source,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    [4, 4],
                    || false,
                );
                assert!(rejected.is_none());
                assert_eq!(ring.next, next, "failed wait cannot advance the ring");
            }
            let (snapshot, state) = ring
                .capture(
                    device,
                    &copy,
                    &source,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    [4, 4],
                    || {
                        waits += 1;
                        true // Previous iteration was synchronously executed below.
                    },
                )
                .unwrap();
            ids.push(snapshot.as_raw() as usize);
            assert_eq!(
                state,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 as u32
            );
            unsafe {
                copy.list.ResourceBarrier(&[crate::host::transition(
                    &snapshot,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
            }
            let (readback, footprint) =
                crate::capture::read_back(device, &copy.list, &snapshot).unwrap();
            unsafe {
                copy.list.ResourceBarrier(&[crate::host::transition(
                    &snapshot,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                )]);
            }
            copy.close();
            host.execute_sync_internal(&copy);
            crate::host::settle_now(crate::host::WHY_SYNC);
            let mut data = std::ptr::null_mut();
            unsafe {
                readback.Map(0, None, Some(&mut data)).unwrap();
                let expected = if i % 2 == 0 {
                    [255, 0, 0, 255]
                } else {
                    [0, 255, 0, 255]
                };
                for y in 0..4 {
                    let row = data
                        .cast::<u8>()
                        .add(footprint.Offset as usize + y * footprint.Footprint.RowPitch as usize);
                    for x in 0..4 {
                        assert_eq!(std::slice::from_raw_parts(row.add(4 * x), 4), expected);
                    }
                }
                readback.Unmap(0, None);
            }
        }
        assert_eq!(waits, 4);
        assert_ne!(ids[0], ids[1]);
        assert_ne!(ids[0], ids[2]);
        assert_ne!(ids[1], ids[2]);
        assert_eq!(ids[0], ids[3]);
        assert_eq!(ids[0], ids[6]);
        let larger = super::super::super::texture(
            device,
            [8, 4],
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_RESOURCE_FLAG_NONE,
            D3D12_RESOURCE_STATE_COPY_SOURCE.0 as u32,
        )
        .unwrap();
        let copy = host.new_list().unwrap();
        assert!(
            ring.capture(
                device,
                &copy,
                &larger,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                [8, 4],
                || false
            )
            .is_none()
        );
        assert_eq!(ring.size, [4, 4]);
        let (snapshot, _) = ring
            .capture(
                device,
                &copy,
                &larger,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                [8, 4],
                || true,
            )
            .unwrap();
        assert_eq!(unsafe { snapshot.GetDesc() }.Width, 8);
        assert_eq!(ring.size, [8, 4]);
        assert!(
            !ids.contains(&(snapshot.as_raw() as usize)),
            "old resources remain retained by their lists"
        );
        copy.close();
        host.execute_sync_internal(&copy);
        crate::host::settle_now(crate::host::WHY_SYNC);
    }
}
