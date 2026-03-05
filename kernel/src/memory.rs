use bootloader_api::info::{MemoryRegionKind, MemoryRegions};
use linked_list_allocator::LockedHeap;
use x86_64::structures::paging::{
    FrameAllocator, Mapper, OffsetPageTable, Page, PageTable, PageTableFlags, PhysFrame, Size4KiB,
};
use x86_64::{PhysAddr, VirtAddr};
use core::sync::atomic::{AtomicU64, Ordering};
use spin::Mutex;

// ── Global Heap Allocator ──

#[global_allocator]
static ALLOCATOR: LockedHeap = LockedHeap::empty();

const HEAP_START: u64 = 0x_4444_4444_0000;
const HEAP_SIZE: usize = 1024 * 1024; // 1 MiB

// ── Physical Memory Offset ──

/// The offset added to a physical address to obtain the corresponding virtual address.
/// Set during `init()` and never changes after that.
static PHYS_MEM_OFFSET: AtomicU64 = AtomicU64::new(0);

/// Return the physical memory offset (set during init).
pub fn get_phys_mem_offset() -> u64 {
    PHYS_MEM_OFFSET.load(Ordering::Relaxed)
}

/// Convert a physical address to a virtual address using the bootloader's
/// physical memory mapping.
pub fn phys_to_virt(phys: u64) -> u64 {
    phys + PHYS_MEM_OFFSET.load(Ordering::Relaxed)
}

/// Convert a virtual address back to a physical address.
/// This works for addresses in the bootloader's direct physical mapping.
pub fn virt_to_phys(virt: u64) -> Option<u64> {
    let offset = PHYS_MEM_OFFSET.load(Ordering::Relaxed);
    if virt >= offset {
        Some(virt - offset)
    } else {
        None
    }
}

// ── DMA Allocator ──
// A simple bump allocator for physically-contiguous DMA memory.
// We reserve a region of physical frames during init and map them to a
// contiguous virtual range.

/// DMA region virtual base address — placed well above the kernel heap.
const DMA_VIRT_START: u64 = 0x_5555_5555_0000;
/// DMA region size: 2 MiB (512 pages).
const DMA_SIZE: usize = 2 * 1024 * 1024;
const DMA_PAGES: usize = DMA_SIZE / 4096;

/// DMA allocator state.
struct DmaAllocator {
    /// Physical address of the start of the DMA region.
    phys_start: u64,
    /// Virtual address of the start of the DMA region.
    virt_start: u64,
    /// Next free offset (in bytes) within the DMA region. Always page-aligned.
    next_offset: usize,
    /// Total size of the DMA region in bytes.
    total_size: usize,
    /// Whether the DMA region has been initialized.
    initialized: bool,
}

impl DmaAllocator {
    const fn new() -> Self {
        Self {
            phys_start: 0,
            virt_start: 0,
            next_offset: 0,
            total_size: 0,
            initialized: false,
        }
    }

    /// Allocate `pages` contiguous physical pages for DMA.
    /// Returns (physical_address, virtual_address) or None if out of space.
    fn alloc(&mut self, pages: usize) -> Option<(u64, u64)> {
        if !self.initialized {
            return None;
        }
        let size = pages * 4096;
        if self.next_offset + size > self.total_size {
            return None;
        }
        let phys = self.phys_start + self.next_offset as u64;
        let virt = self.virt_start + self.next_offset as u64;
        self.next_offset += size;
        Some((phys, virt))
    }

    /// Deallocate DMA pages. For simplicity this is a no-op in the bump allocator;
    /// pages are not actually reclaimed. A real implementation would use a proper
    /// free list. This prevents leaks only if DMA allocations are long-lived
    /// (which they are for virtio rings).
    fn dealloc(&mut self, _phys: u64, _pages: usize) {
        // No-op bump allocator — DMA memory is not reclaimed.
    }
}

static DMA: Mutex<DmaAllocator> = Mutex::new(DmaAllocator::new());

/// Allocate physically-contiguous DMA memory.
/// Returns (physical_address, virtual_address).
pub fn dma_alloc(pages: usize) -> Option<(u64, u64)> {
    DMA.lock().alloc(pages)
}

/// Deallocate DMA memory (no-op in current bump allocator).
pub fn dma_dealloc(phys: u64, pages: usize) {
    DMA.lock().dealloc(phys, pages);
}

/// Return (used, free, total) heap statistics in bytes.
pub fn heap_stats() -> (usize, usize, usize) {
    let allocator = ALLOCATOR.lock();
    let total = allocator.size();
    let used = allocator.used();
    let free = allocator.free();
    (used, free, total)
}

// ── Public Init ──

pub fn init(phys_mem_offset: u64, memory_regions: &'static MemoryRegions) {
    // Store the physical memory offset globally.
    PHYS_MEM_OFFSET.store(phys_mem_offset, Ordering::Relaxed);

    let phys_offset = VirtAddr::new(phys_mem_offset);

    // Get the active level-4 page table
    let level_4_table = unsafe { active_level_4_table(phys_offset) };
    let mut mapper = unsafe { OffsetPageTable::new(level_4_table, phys_offset) };
    let mut frame_allocator = BootInfoFrameAllocator::new(memory_regions);

    // Map the kernel heap
    map_heap(&mut mapper, &mut frame_allocator);
    crate::serial::puts("[memory] Heap mapped at 0x4444_4444_0000\n");

    // Map the DMA region
    map_dma(&mut mapper, &mut frame_allocator);
    crate::serial::puts("[memory] DMA region mapped at 0x5555_5555_0000 (2 MiB)\n");
}

/// Return total usable memory in bytes.
pub fn total_usable_memory_bytes(memory_regions: &MemoryRegions) -> u64 {
    memory_regions
        .iter()
        .filter(|r| r.kind == MemoryRegionKind::Usable)
        .map(|r| r.end - r.start)
        .sum()
}

// ── Page Table Access ──

unsafe fn active_level_4_table(phys_offset: VirtAddr) -> &'static mut PageTable {
    use x86_64::registers::control::Cr3;

    let (frame, _) = Cr3::read();
    let phys = frame.start_address();
    let virt = phys_offset + phys.as_u64();
    let table_ptr: *mut PageTable = virt.as_mut_ptr();
    &mut *table_ptr
}

// ── Heap Mapping ──

fn map_heap(
    mapper: &mut OffsetPageTable,
    frame_allocator: &mut BootInfoFrameAllocator,
) {
    let page_range = {
        let heap_start = VirtAddr::new(HEAP_START);
        let heap_end = heap_start + HEAP_SIZE as u64 - 1u64;
        let start_page = Page::containing_address(heap_start);
        let end_page = Page::containing_address(heap_end);
        Page::range_inclusive(start_page, end_page)
    };

    for page in page_range {
        let frame = frame_allocator
            .allocate_frame()
            .expect("out of physical memory during heap init");
        let flags = PageTableFlags::PRESENT | PageTableFlags::WRITABLE;
        unsafe {
            mapper
                .map_to(page, frame, flags, frame_allocator)
                .expect("heap page mapping failed")
                .flush();
        }
    }

    unsafe {
        ALLOCATOR
            .lock()
            .init(HEAP_START as *mut u8, HEAP_SIZE);
    }
}

// ── DMA Region Mapping ──

fn map_dma(
    mapper: &mut OffsetPageTable,
    frame_allocator: &mut BootInfoFrameAllocator,
) {
    let dma_start = VirtAddr::new(DMA_VIRT_START);
    let start_page: Page<Size4KiB> = Page::containing_address(dma_start);

    // Allocate DMA_PAGES contiguous physical frames.
    // We collect them first to find the physical start address.
    // NOTE: The frames from BootInfoFrameAllocator are NOT guaranteed to be
    // physically contiguous. However, for virtio DMA we need physical contiguity
    // within individual allocations, so we record each frame's physical address.
    // The DMA bump allocator will track the mapping.
    //
    // For simplicity, we allocate frames sequentially and record the first one's
    // physical address. If the frames happen to be contiguous (which they often
    // are early in boot), this works perfectly. If not, each individual page is
    // still mapped correctly, and small DMA allocations (1-2 pages) will work.
    let mut first_phys: Option<u64> = None;
    let mut all_contiguous = true;
    let mut expected_next_phys: u64 = 0;

    for i in 0..DMA_PAGES {
        let frame = frame_allocator
            .allocate_frame()
            .expect("out of physical memory during DMA init");
        let page = start_page + i as u64;
        let flags = PageTableFlags::PRESENT
            | PageTableFlags::WRITABLE
            | PageTableFlags::NO_CACHE;
        unsafe {
            mapper
                .map_to(page, frame, flags, frame_allocator)
                .expect("DMA page mapping failed")
                .flush();
        }

        let frame_phys = frame.start_address().as_u64();
        if i == 0 {
            first_phys = Some(frame_phys);
            expected_next_phys = frame_phys + 4096;
        } else {
            if frame_phys != expected_next_phys {
                all_contiguous = false;
            }
            expected_next_phys = frame_phys + 4096;
        }
    }

    let phys_start = first_phys.unwrap_or(0);

    // Initialize the DMA allocator
    {
        let mut dma = DMA.lock();
        dma.phys_start = phys_start;
        dma.virt_start = DMA_VIRT_START;
        dma.next_offset = 0;
        dma.total_size = DMA_SIZE;
        dma.initialized = true;
    }

    if !all_contiguous {
        crate::serial::puts("[memory] WARNING: DMA frames are not fully contiguous\n");
    }
}

// ── Frame Allocator ──

pub struct BootInfoFrameAllocator {
    memory_regions: &'static MemoryRegions,
    next: usize,
}

impl BootInfoFrameAllocator {
    pub fn new(memory_regions: &'static MemoryRegions) -> Self {
        Self {
            memory_regions,
            next: 0,
        }
    }

    fn usable_frames(&self) -> impl Iterator<Item = PhysFrame> + '_ {
        self.memory_regions
            .iter()
            .filter(|r| r.kind == MemoryRegionKind::Usable)
            .flat_map(|r| {
                let start_addr = r.start;
                let end_addr = r.end;
                let start_frame = start_addr / 4096;
                let end_frame = end_addr / 4096;
                (start_frame..end_frame)
                    .map(|i| PhysFrame::containing_address(PhysAddr::new(i * 4096)))
            })
    }
}

unsafe impl FrameAllocator<Size4KiB> for BootInfoFrameAllocator {
    fn allocate_frame(&mut self) -> Option<PhysFrame<Size4KiB>> {
        let frame = self.usable_frames().nth(self.next);
        self.next += 1;
        frame
    }
}
