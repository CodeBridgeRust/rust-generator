//! FFI bindings for the Rust code generator.
//!
//! All functions use C-compatible types (`*const c_char`, etc.) and
//! are `unsafe` because they operate on raw pointers and manage
//! memory across the FFI boundary.

use rust_generator::{describe as rust_describe, validate_ast_json as rust_validate};

/// Opaque handle to a generator instance (owned via `Box::into_raw`/`drop`).
#[allow(dead_code)]
pub struct GeneratorHandle(*mut std::boxed::Box<dyn rust_generator::GeneratorPlugin>);

// ---------------------------------------------------------------------------
// describe
// ---------------------------------------------------------------------------

/// Returns generator metadata as a JSON string.
///
/// # Safety
/// - `config_json` must be a valid UTF-8 C string.
///
/// # Returns
/// A pointer to a null-terminated JSON string on success, or `NULL` on failure.
/// The caller must free the result with `ffi_free_string`.
#[no_mangle]
pub unsafe extern "C" fn ffi_describe(
    config_json: *const std::os::raw::c_char,
) -> *mut std::os::raw::c_char {
    let config_json = match CStr::from_ptr(config_json).to_str() {
        Ok(s) => s,
        Err(_) => return std::ptr::null_mut(),
    };

    let config: Result<rust_generator::GeneratorConfig, _> = serde_json::from_str(config_json);
    let config = match config {
        Ok(c) => c,
        Err(_) => return std::ptr::null_mut(),
    };

    let info = rust_describe(&config);
    match serde_json::to_string(&info) {
        Ok(json) => strdup(&json),
        Err(_) => std::ptr::null_mut(),
    }
}

// ---------------------------------------------------------------------------
// validate_ast_json
// ---------------------------------------------------------------------------

/// Validates AST JSON and returns a summary as a JSON string.
///
/// # Safety
/// - `ast_json` must be a valid UTF-8 C string.
///
/// # Returns
/// A pointer to a null-terminated JSON string on success (with `*supported` set to non-zero),
/// or `NULL` on failure. The caller must free the result with `ffi_free_string`.
#[no_mangle]
pub unsafe extern "C" fn ffi_validate_ast_json(
    ast_json: *const std::os::raw::c_char,
    supported: *mut std::os::raw::c_int,
) -> *mut std::os::raw::c_char {
    let ast_json = match CStr::from_ptr(ast_json).to_str() {
        Ok(s) => s,
        Err(_) => return std::ptr::null_mut(),
    };

    let info = match rust_validate(ast_json) {
        Ok(i) => i,
        Err(_) => {
            if !supported.is_null() {
                *supported = 0;
            }
            return std::ptr::null_mut();
        }
    };

    if !supported.is_null() {
        *supported = if info.supported { 1 } else { 0 };
    }

    match serde_json::to_string(&info) {
        Ok(json) => strdup(&json),
        Err(_) => std::ptr::null_mut(),
    }
}

// ---------------------------------------------------------------------------
// Memory helpers
// ---------------------------------------------------------------------------

use std::ffi::CStr;
use std::os::raw::c_char;

/// Allocate a heap-allocated C string.
fn strdup(s: &str) -> *mut c_char {
    let bytes = s.as_bytes();
    let ptr = unsafe {
        std::alloc::alloc(std::alloc::Layout::from_size_align(bytes.len() + 1, 1).unwrap())
            as *mut c_char
    };
    if !ptr.is_null() {
        unsafe {
            std::ptr::write_bytes(ptr, 0, bytes.len() + 1);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        }
    }
    ptr
}

/// Free a string allocated by `strdup`.
#[no_mangle]
pub extern "C" fn ffi_free_string(s: *mut c_char) {
    if !s.is_null() {
        unsafe {
            std::alloc::dealloc(
                s as *mut u8,
                std::alloc::Layout::from_size_align(s as usize + 1, 1).unwrap(),
            );
        }
    }
}
