use std::ffi::{c_char, c_void};
use std::sync::OnceLock;

use libloading::Library;

#[cfg(target_os = "linux")]
const LOADER: &str = "libvulkan.so.1";
#[cfg(target_os = "windows")]
const LOADER: &str = "vulkan-1.dll";

type Handle = *mut c_void;
type Function = Option<unsafe extern "system" fn()>;
type GetProcAddr = unsafe extern "system" fn(Handle, *const c_char) -> Function;
type GetFeatures = unsafe extern "system" fn(Handle, *mut c_void);
type CopyBuffer = unsafe extern "system" fn(Handle, Handle, Handle, u32, *const c_void);

struct Loader {
    get_instance_proc_addr: GetProcAddr,
    get_device_proc_addr: GetProcAddr,
    get_physical_device_features2: GetFeatures,
    cmd_copy_buffer: CopyBuffer,
    _library: Library,
}

static LOADED: OnceLock<Option<Loader>> = OnceLock::new();

pub(crate) fn keep_unloaded() {
    let _ = LOADED.set(None);
}

fn loader() -> Option<&'static Loader> {
    LOADED.get_or_init(load).as_ref()
}

fn load() -> Option<Loader> {
    // SAFETY: loading the Vulkan loader runs only its own initialisers.
    let library = unsafe { Library::new(LOADER) }.ok()?;
    // SAFETY: each name is read as the signature the Vulkan specification
    // gives it, and the library stays loaded inside the `Loader` that keeps
    // the pointers.
    unsafe {
        let get_instance_proc_addr: GetProcAddr = *library.get(b"vkGetInstanceProcAddr\0").ok()?;
        let get_device_proc_addr: GetProcAddr = *library.get(b"vkGetDeviceProcAddr\0").ok()?;
        let get_physical_device_features2: GetFeatures =
            *library.get(b"vkGetPhysicalDeviceFeatures2\0").ok()?;
        let cmd_copy_buffer: CopyBuffer = *library.get(b"vkCmdCopyBuffer\0").ok()?;
        Some(Loader {
            get_instance_proc_addr,
            get_device_proc_addr,
            get_physical_device_features2,
            cmd_copy_buffer,
            _library: library,
        })
    }
}

/// # Safety
/// The Vulkan specification's requirements for `vkGetInstanceProcAddr`.
#[unsafe(no_mangle)]
#[allow(
    non_snake_case,
    reason = "the name is the Vulkan loader's symbol, which ggml links by"
)]
unsafe extern "system" fn vkGetInstanceProcAddr(instance: Handle, name: *const c_char) -> Function {
    // SAFETY: the caller's arguments reach the loader's own entry point.
    unsafe { (loader()?.get_instance_proc_addr)(instance, name) }
}

/// # Safety
/// The Vulkan specification's requirements for `vkGetDeviceProcAddr`.
#[unsafe(no_mangle)]
#[allow(
    non_snake_case,
    reason = "the name is the Vulkan loader's symbol, which ggml links by"
)]
unsafe extern "system" fn vkGetDeviceProcAddr(device: Handle, name: *const c_char) -> Function {
    let loader = loader().expect("a device comes from the loaded Vulkan loader");
    // SAFETY: the caller's arguments reach the loader's own entry point.
    unsafe { (loader.get_device_proc_addr)(device, name) }
}

/// # Safety
/// The Vulkan specification's requirements for `vkGetPhysicalDeviceFeatures2`.
#[unsafe(no_mangle)]
#[allow(
    non_snake_case,
    reason = "the name is the Vulkan loader's symbol, which ggml links by"
)]
unsafe extern "system" fn vkGetPhysicalDeviceFeatures2(
    physical_device: Handle,
    features: *mut c_void,
) {
    let loader = loader().expect("a physical device comes from the loaded Vulkan loader");
    // SAFETY: the caller's arguments reach the loader's own entry point.
    unsafe { (loader.get_physical_device_features2)(physical_device, features) }
}

/// # Safety
/// The Vulkan specification's requirements for `vkCmdCopyBuffer`.
#[unsafe(no_mangle)]
#[allow(
    non_snake_case,
    reason = "the name is the Vulkan loader's symbol, which ggml links by"
)]
unsafe extern "system" fn vkCmdCopyBuffer(
    command_buffer: Handle,
    source: Handle,
    destination: Handle,
    region_count: u32,
    regions: *const c_void,
) {
    let loader = loader().expect("a command buffer comes from the loaded Vulkan loader");
    // SAFETY: the caller's arguments reach the loader's own entry point.
    unsafe { (loader.cmd_copy_buffer)(command_buffer, source, destination, region_count, regions) }
}
