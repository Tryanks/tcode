#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{CStr, c_void};
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicPtr, Ordering};

    include!(concat!(env!("OUT_DIR"), "/symbols.rs"));

    static SLOTS: [AtomicPtr<c_void>; COUNT] =
        [const { AtomicPtr::new(unloaded as *mut c_void) }; COUNT];

    core::arch::global_asm!(
        include_str!(concat!(env!("OUT_DIR"), "/trampolines.s")),
        slots = sym SLOTS,
    );

    #[unsafe(no_mangle)]
    #[allow(
        non_upper_case_globals,
        reason = "the name is the library's symbol, which the binding links by"
    )]
    static g_param_spec_types: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

    extern "C" fn unloaded() -> ! {
        eprintln!(
            "tcode: a GTK or WebKitGTK function was called that is not loaded \
             (gtk_dlopen::load failed, was not called, or the installed library is older)"
        );
        std::process::abort()
    }

    pub fn load() -> Result<(), String> {
        static RESULT: OnceLock<Result<(), String>> = OnceLock::new();
        RESULT.get_or_init(load_all).clone()
    }

    fn load_all() -> Result<(), String> {
        let mut handles = Vec::with_capacity(LIBRARIES.len());
        for (soname, _) in LIBRARIES {
            // SAFETY: `soname` is NUL-terminated; a library's constructors are
            // what the dynamic loader would have run at startup.
            let handle =
                unsafe { libc::dlopen(soname.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
            if handle.is_null() {
                return Err(last_error(soname));
            }
            handles.push(handle);
        }
        for ((_, range), handle) in LIBRARIES.iter().zip(handles) {
            for index in range.clone() {
                // SAFETY: `handle` is open and never closed; the name is
                // NUL-terminated.
                let address = unsafe { libc::dlsym(handle, NAMES[index].as_ptr()) };
                if !address.is_null() {
                    SLOTS[index].store(address, Ordering::Release);
                }
            }
        }
        // SAFETY: every library is loaded globally by now; the name is
        // NUL-terminated.
        let types = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"g_param_spec_types".as_ptr()) };
        if types.is_null() {
            return Err("libgobject-2.0 has no g_param_spec_types".into());
        }
        // SAFETY: the symbol is a pointer GObject's initializer has set.
        g_param_spec_types.store(unsafe { *types.cast::<*mut c_void>() }, Ordering::Release);
        Ok(())
    }

    fn last_error(soname: &CStr) -> String {
        // SAFETY: dlerror returns a NUL-terminated string or null.
        let error = unsafe { libc::dlerror() };
        if error.is_null() {
            format!("{} could not be loaded", soname.to_string_lossy())
        } else {
            // SAFETY: checked non-null above.
            unsafe { CStr::from_ptr(error) }
                .to_string_lossy()
                .into_owned()
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::load;
