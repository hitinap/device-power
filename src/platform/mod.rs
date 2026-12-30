#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::scan_devices;

#[cfg(not(windows))]
pub fn scan_devices() -> Vec<crate::model::Device> {
    Vec::new()
}
