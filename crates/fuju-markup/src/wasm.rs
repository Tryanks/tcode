//! The JS worker writes one request into this module's buffer, then reads the result.
//! Wasm's linear memory is entirely private to each worker and never shared with .NET.
use std::cell::RefCell;

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn markup_input(size: usize) -> *mut u8 {
    if size > 4 * 1024 * 1024 {
        return std::ptr::null_mut();
    }
    INPUT.with_borrow_mut(|input| {
        input.resize(size, 0);
        input.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn markup_render() -> usize {
    let reply = INPUT.with_borrow(|input| -> Result<_, String> {
        let args: serde_json::Value = serde_json::from_slice(input).map_err(|e| e.to_string())?;
        super::render(args["type"].as_str().unwrap_or(""), &args)
    });
    OUTPUT.with_borrow_mut(|output| {
        output.clear();
        let json = reply.unwrap_or_else(|why| serde_json::json!({"error":why}));
        if serde_json::to_writer(&mut *output, &json).is_err() {
            output.clear();
        }
        output.len()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn markup_output() -> *const u8 {
    OUTPUT.with_borrow(|output| output.as_ptr())
}
