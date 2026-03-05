// net/virtio_hal.rs — Hardware Abstraction Layer for virtio-drivers
//
// Implements the `virtio_drivers::Hal` trait so the virtio-net driver
// can allocate DMA memory, share buffers with the device, and access
// MMIO regions.
//
// On x86_64 without IOMMU the guest physical addresses equal the
// "device-visible" physical addresses, so share/unshare are simple
// identity operations.

use core::ptr::NonNull;
use virtio_drivers::{BufferDirection, Hal, PhysAddr, PAGE_SIZE};

/// Our kernel's HAL implementation for virtio-drivers.
pub struct OsHal;

unsafe impl Hal for OsHal {
    /// Allocate `pages` physically-contiguous pages for DMA.
    /// Returns (physical_addr, virtual_ptr).
    fn dma_alloc(
        pages: usize,
        _direction: BufferDirection,
    ) -> (PhysAddr, NonNull<u8>) {
        match crate::memory::dma_alloc(pages) {
            Some((phys, virt)) => {
                // Zero-fill the allocated region for safety
                unsafe {
                    core::ptr::write_bytes(virt as *mut u8, 0, pages * PAGE_SIZE);
                }
                let ptr = NonNull::new(virt as *mut u8)
                    .expect("DMA virt address is null");
                (phys as PhysAddr, ptr)
            }
            None => {
                // virtio-drivers expects a valid allocation. If we fail, we
                // log and provide a dummy value that will likely cause a
                // controlled failure later. In practice this should not happen
                // if we've reserved enough DMA memory.
                crate::serial::puts("[virtio-hal] ERROR: DMA alloc failed\n");
                panic!("DMA allocation failed");
            }
        }
    }

    /// Deallocate DMA pages.
    unsafe fn dma_dealloc(
        paddr: PhysAddr,
        _vaddr: NonNull<u8>,
        pages: usize,
    ) -> i32 {
        crate::memory::dma_dealloc(paddr as u64, pages);
        0
    }

    /// Convert a physical MMIO address to a virtual pointer.
    /// Since the bootloader maps all physical memory at a fixed offset,
    /// we just add the offset.
    unsafe fn mmio_phys_to_virt(
        paddr: PhysAddr,
        _size: usize,
    ) -> NonNull<u8> {
        let virt = crate::memory::phys_to_virt(paddr as u64);
        NonNull::new(virt as *mut u8)
            .expect("mmio_phys_to_virt produced null pointer")
    }

    /// Share a buffer with the device. On x86_64 without IOMMU, we just
    /// return the physical address of the buffer.
    unsafe fn share(
        buffer: NonNull<[u8]>,
        _direction: BufferDirection,
    ) -> PhysAddr {
        let virt = buffer.as_ptr() as *const u8 as u64;
        // Try to convert via the offset mapping
        match crate::memory::virt_to_phys(virt) {
            Some(phys) => phys as PhysAddr,
            None => {
                // The buffer might be in the DMA region, which has its own
                // virtual-to-physical mapping. For the DMA region, virt_start
                // maps to phys_start with a known relationship.
                // Fall back: try computing from the global offset.
                let offset = crate::memory::get_phys_mem_offset();
                if virt >= offset {
                    (virt - offset) as PhysAddr
                } else {
                    // The buffer is in kernel virtual space (heap or DMA).
                    // For DMA region: virt = DMA_VIRT_START + offset_in_region
                    // phys = DMA_PHYS_START + offset_in_region
                    // We don't directly know DMA_PHYS_START here, but
                    // the DMA allocator in memory.rs tracks it.
                    // As a last resort, just return the virt address and hope
                    // the identity mapping holds.
                    crate::serial::puts("[virtio-hal] WARNING: cannot translate virt to phys\n");
                    virt as PhysAddr
                }
            }
        }
    }

    /// Unshare a buffer. On x86_64 without IOMMU this is a no-op.
    unsafe fn unshare(
        _paddr: PhysAddr,
        _buffer: NonNull<[u8]>,
        _direction: BufferDirection,
    ) {
        // No-op: no IOMMU to unconfigure.
    }
}
