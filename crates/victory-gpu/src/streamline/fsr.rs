//! AMD FSR 3 frame generation, stubbed off: this fork serves DLSS only.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

pub(crate) mod camera {
    #[derive(Clone, Copy, Debug, Default)]
    pub(crate) struct Pose;

    #[derive(Default)]
    pub(crate) struct Recording;

    impl Recording {
        pub(crate) fn mark_upscale(&self) {}

        pub(crate) fn submitted(&self, _there: Option<([u32; 2], [f32; 2])>) -> Option<Pose> {
            None
        }
    }

    #[derive(Default)]
    pub(crate) struct MissingCameraWarning;

    impl MissingCameraWarning {
        pub(crate) fn observe(&mut self, _there: bool) -> bool {
            false
        }
    }

    pub(crate) fn clear() {}
}

pub(crate) fn asked_from_env() -> bool {
    false
}
pub(crate) fn ml_requested() -> bool {
    false
}
pub(crate) fn loaded() -> bool {
    false
}
pub(crate) fn ml_active() -> bool {
    false
}
pub(crate) fn dir_from_env() -> PathBuf {
    PathBuf::new()
}
pub(crate) fn init(_dir: &Path) -> bool {
    false
}
pub(crate) fn noting() -> bool {
    false
}
pub(crate) fn live_swap_chain() -> bool {
    false
}
pub(crate) fn shown_per_frame() -> Option<u32> {
    None
}
pub(crate) fn swap_chain(
    _factory: &IDXGIFactory2,
    _device: &ID3D12Device,
    _queue: &ID3D12CommandQueue,
    _hwnd: HWND,
    _desc: &DXGI_SWAP_CHAIN_DESC1,
) -> Option<IDXGISwapChain3> {
    None
}
pub(crate) fn resizing() {}
pub(crate) fn drop_swap_chain() {}
pub(crate) fn before_present(
    _device: &ID3D12Device,
    _swap_chain: &IDXGISwapChain3,
    _list: &ID3D12GraphicsCommandList,
    _size: [u32; 2],
    _format: DXGI_FORMAT,
    _base: (&ID3D12Resource, u32),
    _two_planes: bool,
    _video: bool,
) {
}
pub(crate) fn presented(_swap_chain: &IDXGISwapChain3, _frame: u64) {}
pub(crate) fn line_counts() -> Option<(u64, u64, u64, u64)> {
    None
}
